use super::*;
use serde_json::json;

#[test]
fn persistent_edges_choose_transitive_deterministic_groups_without_title_matching() {
    let map = groups_for(
        ["4".into(), "7".into(), "ne-a-1".into()],
        vec![
            ("mc-a-1".into(), "ne-a-1".into()),
            ("4".into(), "mc-a-1".into()),
        ],
    );
    for id in ["4", "mc-a-1", "ne-a-1"] {
        assert_eq!(map[id], "4");
    }
    assert_eq!(map["7"], "7");
}

#[tokio::test]
async fn reversible_preferences_survive_restart_without_provider_and_isolate_accounts() {
    let base = tempfile::tempdir().unwrap();
    let path = base.path().join("visibility.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    let artist = {
        let mut tx = db.begin().await.unwrap();
        let artist: crate::metadata::deezer::DiscoveryArtist =
            serde_json::from_value(json!({"id":"21","name":"Fixture"})).unwrap();
        let id = crate::catalog::artist_identity::import(&mut tx, artist)
            .await
            .unwrap()
            .id;
        tx.commit().await.unwrap();
        id
    };
    for user in ["viewer-1", "viewer-2"] {
        sqlx::query("INSERT INTO users VALUES(?1,?1,?1,'fake','user','active',1,1,1)")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
    }
    let snapshot = json!({
        "artists": [],"tracks": [],"next_offset": null,"partial": false,
        "albums": [
            {"id":"89","title":"Demo (Live)","artist":{"id":"21","name":"Fixture"},"release_date":"2025-08-08","release_type":"album"},
            {"id":"90","title":"Demo (Live)","artist":{"id":"22","name":"Unrelated"},"release_type":"album"},
            {"id":"91","title":"Demo","artist":{"id":"21","name":"Fixture"},"release_type":"album"}
        ]
    });
    sqlx::query("INSERT INTO artist_identity_page_snapshots VALUES ('21',?,1)")
        .bind(snapshot.to_string())
        .execute(&db)
        .await
        .unwrap();

    {
        let mut tx = db.begin().await.unwrap();
        assert!(matches!(
            visibility(&mut tx, "viewer-1", &artist, Some(("90", true))).await,
            Err(AuthFailure::ReleaseNotFound)
        ));
        let first = visibility(&mut tx, "viewer-1", &artist, Some(("89", true)))
            .await
            .unwrap();
        assert_eq!(first.hidden_releases.len(), 1);
        assert_eq!(first.hidden_releases[0].title, "Demo (Live)");
        let repeated = visibility(&mut tx, "viewer-1", &artist, Some(("89", true)))
            .await
            .unwrap();
        assert_eq!(repeated.hidden_releases.len(), 1);
        assert!(visibility(&mut tx, "viewer-2", &artist, None)
            .await
            .unwrap()
            .hidden_releases
            .is_empty());
        assert_eq!(
            private(first).headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        tx.commit().await.unwrap();
    }
    sqlx::query("DELETE FROM artist_identity_page_snapshots")
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    let db = crate::open_database(&path).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    let previous = visibility(&mut tx, "viewer-1", &artist, None)
        .await
        .unwrap();
    assert!(previous.release_visibility_ids.is_empty());
    assert_eq!(previous.hidden_releases[0].release_id, "89");
    let restored = visibility(&mut tx, "viewer-1", &artist, Some(("89", false)))
        .await
        .unwrap();
    assert!(restored.hidden_releases.is_empty());
    assert!(
        visibility(&mut tx, "viewer-1", &artist, Some(("89", false)))
            .await
            .unwrap()
            .hidden_releases
            .is_empty()
    );
    tx.commit().await.unwrap();
}

fn exact_artist(id: &str, name: &str) -> serde_json::Value {
    json!({ "id":id, "name":name })
}

fn album(id: &str, title: &str, artist: serde_json::Value) -> serde_json::Value {
    json!({"id":id,"title":title,"artist":artist,"release_date":"2025-08-08","release_type":"album"})
}

fn track(
    id: &str,
    album: serde_json::Value,
    artist: serde_json::Value,
    contributors: Vec<serde_json::Value>,
) -> serde_json::Value {
    json!({"id":id,"title":"Fixture track","album":album,"artist":artist,"contributors":contributors,"duration_ms":180_000})
}

#[tokio::test]
async fn exact_guest_visibility_is_private_to_account_and_discography() {
    use axum::{
        body::{to_bytes, Body},
        http::{Method, Request, StatusCode},
    };
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use tower::ServiceExt;

    let folder = tempfile::tempdir().unwrap();
    let db = crate::open_database(&folder.path().join("guest-visibility.sqlite"))
        .await
        .unwrap();
    let password = "test passphrase for local administrators only";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    for (name, normalized) in [
        ("ListenerOne", "listenerone"),
        ("ListenerTwo", "listenertwo"),
    ] {
        sqlx::query(
            "INSERT INTO users SELECT ?,?,?,password_hash,'user','active',1,created_at,updated_at
                     FROM users WHERE role='admin'",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(name)
        .bind(normalized)
        .execute(&db)
        .await
        .unwrap();
    }
    let guest = exact_artist("21", "Guest");
    let host = exact_artist("22", "Host");
    let lookalike = exact_artist("23", "Guest");
    let guest_album = album("89", "Guest appearance", host.clone());
    let lead_track_album = album("92", "Guest sings lead", host.clone());
    let uncredited_album = album("90", "Uncredited lookalike", host.clone());
    let unrelated_album = album("91", "Related card without a credit", host.clone());
    let wrong_provider = album("93", "Wrong-provider track ID", host.clone());
    let alias_provider = album("94", "Same number, different source", host.clone());
    let snapshot = json!({
        "artists": [guest.clone()],
        "tracks": [
            track("810", guest_album.clone(), host.clone(), vec![guest.clone()]),
            track("811", lead_track_album.clone(), guest.clone(), vec![]),
            track("812", uncredited_album.clone(), host.clone(), vec![lookalike.clone()]),
            track("ne-t-813", wrong_provider.clone(), host.clone(), vec![guest.clone()]),
            track("814", alias_provider.clone(), host.clone(), vec![exact_artist("ne-b-21", "Guest")])
        ],
        "albums": [uncredited_album, unrelated_album, wrong_provider, alias_provider],
        "next_offset": null, "partial": false
    }).to_string();
    let host_snapshot = json!({
        "artists": [host.clone()], "tracks": [], "albums": [guest_album], "next_offset": null, "partial": false
    }).to_string();
    let mut ids = Vec::new();
    {
        let mut tx = db.begin().await.unwrap();
        for artist in [guest, host, lookalike] {
            let profile = crate::catalog::artist_identity::import(
                &mut tx,
                serde_json::from_value(artist).unwrap(),
            )
            .await
            .unwrap();
            ids.push(profile.id);
        }
        tx.commit().await.unwrap();
    }
    let guest_id = &ids[0];
    let host_id = &ids[1];
    let unrelated_id = &ids[2];
    sqlx::query("INSERT INTO artist_identity_page_snapshots VALUES ('21',?,1),('22',?,1)")
        .bind(&snapshot)
        .bind(&host_snapshot)
        .execute(&db)
        .await
        .unwrap();

    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let auth = crate::auth::auth_router(db.clone(), &folder.path().join("key.pem"))
        .await
        .unwrap();
    let login = |username: &'static str| {
        let auth = auth.clone();
        async move {
            let response = auth.oneshot(
                Request::post("/v1/auth/login")
                    .extension(peer)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(json!({"username":username,"password":password,
                        "device":{"id":Uuid::new_v4(),"name":"Visibility fixture","platform":"windows"}}).to_string())).unwrap(),
            ).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let one = login("ListenerOne").await;
    let two = login("ListenerTwo").await;
    let app = super::super::recording_routes().with_state(Arc::new(Catalog {
        artist_evidence_flight: Default::default(),
        smart_search_cache: Default::default(),
        database: db.clone(),
        cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
        embedding_attempts: Default::default(),
        embedding_claim_attempts: Default::default(),
        metadata_import_attempts: Default::default(),
        discovery_recording_attempts: Default::default(),
        discovery_artwork_attempts: Default::default(),
        metadata: None,
        discovery: None,
        bandcamp: None,
        netease: None,
        monochrome: None,
        khinsider: None,
        artwork: None,
        local_identity: Default::default(),
    }));
    let request = |artist: &str, token: Option<&str>, change: Option<(&str, bool)>| {
        let path = format!("/v1/me/artist-discographies/{artist}/release-visibility");
        let mut req = if let Some((release, _)) = change {
            Request::builder()
                .method(Method::PUT)
                .uri(format!("{path}/{release}"))
        } else {
            Request::get(path)
        }
        .extension(peer)
        .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            req = req.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = change.map_or_else(Body::empty, |(_, hide)| {
            Body::from(json!({"hidden":hide}).to_string())
        });
        let app = app.clone();
        async move {
            let response = app.oneshot(req.body(body).unwrap()).await.unwrap();
            let status = response.status();
            let cache = response.headers().get(header::CACHE_CONTROL).cloned();
            let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
            (
                status,
                cache,
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            )
        }
    };
    assert_eq!(
        request(guest_id, None, Some(("89", true))).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, cache, payload) = request(guest_id, Some(&one), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cache.unwrap().to_str().unwrap(), "private, no-store");
    assert_eq!(
        payload["release_visibility_ids"],
        json!({"89":"89","92":"92"})
    );
    for release in ["90", "91", "93", "94"] {
        assert_eq!(
            request(guest_id, Some(&one), Some((release, true))).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        request(unrelated_id, Some(&one), Some(("89", true)))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (status, _, hidden) = request(guest_id, Some(&one), Some(("89", true))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hidden["hidden_releases"][0]["title"], "Guest appearance");
    assert_eq!(
        request(guest_id, Some(&two), None).await.2["hidden_releases"],
        json!([])
    );
    let own = request(host_id, Some(&one), None).await.2;
    assert_eq!(own["hidden_releases"], json!([]));
    assert_eq!(own["release_visibility_ids"], json!({"89":"89"}));

    let raw: String = sqlx::query_scalar(
        "SELECT payload FROM artist_identity_page_snapshots WHERE discovery_id='21'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(raw, snapshot);
    let merges: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artist_release_decisions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(merges, 0);
    sqlx::query("DELETE FROM artist_identity_page_snapshots WHERE discovery_id='21'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        request(guest_id, Some(&one), None).await.2["hidden_releases"][0]["release_id"],
        "89"
    );
    let (status, _, restored) = request(guest_id, Some(&one), Some(("89", false))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restored["hidden_releases"], json!([]));
}
