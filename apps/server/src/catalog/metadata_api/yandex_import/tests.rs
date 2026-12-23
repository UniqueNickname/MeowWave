use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use tower::ServiceExt;

fn album(id: &str, track: &str, kind: &str) -> Value {
    json!({"releaseId":id,"releaseType":kind,"title":if kind=="ALBUM" {"Full album"} else {"Tune"},
        "trackCount":1,"releaseDate":"2024-01-01T00:00:00.000Z","artists":[{"artistId":"10","name":"Artist"}],
        "tracks":[{"trackId":track,"releaseId":id,"title":"Tune","duration":125000,"discNumber":1,"trackNumber":1,
                  "artists":[{"artistId":"10","name":"Artist"}]}]})
}

#[tokio::test]
async fn yandex_artist_analysis_is_checkpointed_and_reused_before_model_track_selection() {
    let _gate = crate::ai::TEST_MODEL_GATE.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("yandex.sqlite"))
        .await
        .unwrap();
    let password = "synthetic yandex password";
    crate::auth::bootstrap_admin(&db, "Owner", password)
        .await
        .unwrap();
    let peer = ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap());
    let login = crate::auth::auth_router(db.clone(), &dir.path().join("fixture.key"))
        .await
        .unwrap()
        .oneshot(
            Request::post("/v1/auth/login")
                .extension(peer)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({"username":"Owner","password":password,
                 "device":{"id":Uuid::new_v4(),"name":"Fixture","platform":"windows"}})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let login: Value =
        serde_json::from_slice(&to_bytes(login.into_body(), 65_536).await.unwrap()).unwrap();
    let auth = format!("Bearer {}", login["access_token"].as_str().unwrap());
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE username='Owner'")
        .fetch_one(&db)
        .await
        .unwrap();
    let preview = Uuid::new_v4();
    let second_preview = Uuid::new_v4();
    let csv_preview = Uuid::new_v4();
    let files_preview = Uuid::new_v4();
    let json_preview = Uuid::new_v4();
    let m3u_preview = Uuid::new_v4();
    let m3u8_preview = Uuid::new_v4();
    let manual_preview = Uuid::new_v4();
    for (preview, source) in [
        (preview, "yandex"),
        (second_preview, "yandex"),
        (csv_preview, "csv"),
        (files_preview, "local_files"),
        (json_preview, "json"),
        (m3u_preview, "m3u"),
        (m3u8_preview, "m3u8"),
        (manual_preview, "manual"),
    ] {
        sqlx::query("INSERT INTO import_previews(id,user_id,source,checksum,counts,created_at,expires_at) VALUES(?,?,?,?,'{}',0,9223372036854775807)")
            .bind(preview.to_string()).bind(&user).bind(source).bind("a".repeat(64)).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO import_preview_items(preview_id,position,line_id,payload,state,candidates) VALUES(?,0,'line',?,'unmatched','[]')")
            .bind(preview.to_string()).bind(json!({"line_id":"line","title":"Tune","artists":["Artist"],"duration_ms":125000}).to_string())
            .execute(&db).await.unwrap();
    }
    let artist_calls = Arc::new(AtomicUsize::new(0));
    let release_calls = Arc::new(AtomicUsize::new(0));
    let search_calls = Arc::new(AtomicUsize::new(0));
    let stage = Arc::new(AtomicUsize::new(0));
    let fixture_stage = stage.clone();
    let (artists, releases, searches) = (
        artist_calls.clone(),
        release_calls.clone(),
        search_calls.clone(),
    );
    let (_, mut catalog) =
        crate::catalog::router(db.clone(), XChaCha20Poly1305::new(&[9; 32].into()));
    let state = Arc::get_mut(&mut catalog).unwrap();
    state.discovery = None;
    state.netease = None;
    state.bandcamp = None;
    state.khinsider = None;
    state.metadata = None;
    state.monochrome = Some(crate::metadata::monochrome::Monochrome::for_json_fixture(
        db.clone(),
        Arc::new(move |path| match path {
            "/search/artists" => {
                searches.fetch_add(1, Ordering::SeqCst);
                Ok(json!({"artists":[{"artistId":"10","name":"Artist"}]}))
            }
            "/artists/10" => {
                artists.fetch_add(1, Ordering::SeqCst);
                let mut releases = vec![album("55", "42", "ALBUM"), album("56", "43", "SINGLE")];
                if fixture_stage.load(Ordering::SeqCst) == 1 {
                    releases[1]["title"] = json!("Renamed single");
                    releases.push(album("57", "44", "ALBUM"));
                }
                if fixture_stage.load(Ordering::SeqCst) >= 2 {
                    releases.remove(1);
                }
                if fixture_stage.load(Ordering::SeqCst) == 3 {
                    releases[0]["trackCount"] = json!(2);
                }
                Ok(json!({"artistId":"10","name":"Artist","albums":releases,
                    "topTracks":album("55","42","ALBUM")["tracks"]}))
            }
            "/releases/55" => {
                releases.fetch_add(1, Ordering::SeqCst);
                let mut release = album("55", "42", "ALBUM");
                if fixture_stage.load(Ordering::SeqCst) == 3 {
                    release["trackCount"] = json!(2);
                    release["tracks"].as_array_mut().unwrap().push(json!({"trackId":"45","releaseId":"55","title":"New track","duration":126000,"discNumber":1,"trackNumber":2,"artists":[{"artistId":"10","name":"Artist"}]}));
                }
                Ok(release)
            }
            "/releases/56" => {
                releases.fetch_add(1, Ordering::SeqCst);
                let mut release = album("56", "43", "SINGLE");
                if fixture_stage.load(Ordering::SeqCst) == 1 {
                    release["title"] = json!("Renamed single");
                }
                Ok(release)
            }
            "/releases/57" => {
                releases.fetch_add(1, Ordering::SeqCst);
                Ok(album("57", "44", "ALBUM"))
            }
            _ => Err(MetadataError::Unavailable),
        }),
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let model = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |Json(body): Json<Value>| {
            let counted = counted.clone();
            async move {
                let input: Value =
                    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(input["candidates"].as_array().unwrap().len(), 2);
                counted.fetch_add(1, Ordering::SeqCst);
                // Deliberately select the single: the same-recording album wins.
                Json(json!({"choices":[{"message":{"content":"{\"index\":1}"}}]}))
            }
        }),
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", socket.local_addr().unwrap());
    let worker = tokio::spawn(async move { axum::serve(socket, model).await.unwrap() });
    sqlx::query("UPDATE ai_settings SET enabled=1,model='fixture',base_url=? WHERE id=1")
        .bind(url)
        .execute(&db)
        .await
        .unwrap();
    let router = recording_routes().with_state(catalog.clone());
    let job = Uuid::new_v4();
    let request = |job: Uuid, preview: Uuid, track: Option<Value>| {
        let router = router.clone();
        let auth = auth.clone();
        async move {
            let mut body = json!({"job_id":job,"preview_id":preview,"artist":"Artist"});
            if let Some(track) = track {
                body["track"] = track;
            }
            let response = router
                .oneshot(
                    Request::post("/v1/catalog/import/yandex/analyze")
                        .extension(peer)
                        .header(header::AUTHORIZATION, auth)
                        .header(header::CONTENT_TYPE, "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            serde_json::from_slice::<Value>(&to_bytes(response.into_body(), 65536).await.unwrap())
                .unwrap()
        }
    };
    let first = request(job, preview, None).await;
    assert_eq!(first["done"], false);
    assert_eq!(first["releases_total"], 2);
    let done = request(job, preview, None).await;
    assert_eq!(done["done"], true);
    assert_eq!(search_calls.load(Ordering::SeqCst), 1);
    assert_eq!(artist_calls.load(Ordering::SeqCst), 1);
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    let choice = request(
        job,
        preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
    )
    .await;
    assert_eq!(choice["choice"]["id"], "mc-t-42");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(request(job, preview, None).await["done"], true);
    let _ = request(
        job,
        preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
    )
    .await;
    assert_eq!(search_calls.load(Ordering::SeqCst), 1);
    assert_eq!(artist_calls.load(Ordering::SeqCst), 1);
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    // A new playlist and job must reuse the same analysis rather than touch providers.
    let timestamp: i64 =
        sqlx::query_scalar("SELECT updated_at FROM yandex_import_artist_cache WHERE user_id=?")
            .bind(&user)
            .fetch_one(&db)
            .await
            .unwrap();
    let second_job = Uuid::new_v4();
    assert_eq!(
        request(second_job, second_preview, None).await["done"],
        true
    );
    let choice = request(
        second_job,
        second_preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
    )
    .await;
    assert_eq!(choice["choice"]["id"], "mc-t-42");
    assert_eq!(search_calls.load(Ordering::SeqCst), 1);
    assert_eq!(artist_calls.load(Ordering::SeqCst), 1);
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    let after: i64 =
        sqlx::query_scalar("SELECT updated_at FROM yandex_import_artist_cache WHERE user_id=?")
            .bind(&user)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        timestamp, after,
        "cache hits must not extend the refresh interval"
    );
    // CSV and local-audio matching use the same completed index.
    assert_eq!(
        request(Uuid::new_v4(), csv_preview, None).await["done"],
        true
    );
    let choice = request(
        Uuid::new_v4(),
        csv_preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
    )
    .await;
    assert_eq!(choice["choice"]["id"], "mc-t-42");
    assert_eq!(
        request(Uuid::new_v4(), files_preview, None).await["done"],
        true
    );
    let choice = request(
        Uuid::new_v4(),
        files_preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000,"album":"Tune"})),
    )
    .await;
    assert_eq!(
        choice["choice"]["id"], "mc-t-43",
        "the physical file's tagged single must win over an album"
    );
    let choice = request(
        Uuid::new_v4(),
        files_preview,
        Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
    )
    .await;
    assert_eq!(
        choice["choice"]["id"], "mc-t-43",
        "model choice for a physical file is not overridden by playlist album preference"
    );
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    assert_eq!(search_calls.load(Ordering::SeqCst), 1);
    for file_preview in [json_preview, m3u_preview, m3u8_preview] {
        assert_eq!(
            request(Uuid::new_v4(), file_preview, None).await["done"],
            true
        );
        let choice = request(
            Uuid::new_v4(),
            file_preview,
            Some(json!({"title":"Tune","artists":["Artist"],"duration_ms":125000})),
        )
        .await;
        assert_eq!(choice["choice"]["id"], "mc-t-42");
    }
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    assert_eq!(search_calls.load(Ordering::SeqCst), 1);
    assert!(preview_owner(
        &catalog,
        &user,
        &Input {
            _job_id: Uuid::new_v4(),
            preview_id: manual_preview,
            artist: "Artist".into(),
            track: None
        }
    )
    .await
    .is_err());
    assert!(preview_owner(
        &catalog,
        "another account",
        &Input {
            _job_id: Uuid::new_v4(),
            preview_id: files_preview,
            artist: "Artist".into(),
            track: None
        }
    )
    .await
    .is_err());
    assert!(preview_owner(
        &catalog,
        &user,
        &Input {
            _job_id: Uuid::new_v4(),
            preview_id: files_preview,
            artist: "Wrong artist".into(),
            track: None
        }
    )
    .await
    .is_err());
    // Cache cannot be used across account scope or changed policy.
    let (_, signature) = policy(&catalog).await.unwrap();
    assert!(cache::load(&db, "other", "artist", &signature)
        .await
        .unwrap()
        .is_none());
    assert!(cache::load(&db, &user, "artist", "new policy")
        .await
        .unwrap()
        .is_none());
    // Incomplete Spotify credits are authorized only by the stored source row.
    let spotify_input = Input {
        _job_id: Uuid::new_v4(),
        preview_id: json_preview,
        artist: "Artist".into(),
        track: Some(
            serde_json::from_value(
                json!({"title":"Tune","artists":["Artist"],"duration_ms":125000}),
            )
            .unwrap(),
        ),
    };
    assert!(
        !preview_owner(&catalog, &user, &spotify_input)
            .await
            .unwrap()
            .1
    );
    sqlx::query("UPDATE import_preview_items SET provider_ref=? WHERE preview_id=?")
        .bind("spotify:track:AAAAAAAAAAAAAAAAAAAAAA")
        .bind(json_preview.to_string())
        .execute(&db)
        .await
        .unwrap();
    assert!(
        preview_owner(&catalog, &user, &spotify_input)
            .await
            .unwrap()
            .1
    );
    // A JSON collaboration may have two credits without artist profiles.
    // The already-indexed artist's track is still valid.
    let collab =
        json!({"title":"Tune","artists":["Unknown A","Artist","Unknown B"],"duration_ms":125000});
    sqlx::query("UPDATE import_preview_items SET payload=? WHERE preview_id=?")
        .bind(json!({"line_id":"line","title":"Tune","artists":["Unknown A","Artist","Unknown B"],"duration_ms":125000}).to_string())
        .bind(json_preview.to_string()).execute(&db).await.unwrap();
    assert!(request(second_job, json_preview, Some(collab.clone())).await["choice"].is_null());
    for name in ["unknown a", "unknown b"] {
        cache::save(
            &db,
            &user,
            name,
            &signature,
            &cache::Index::new(name.into(), vec![], false),
        )
        .await
        .unwrap();
    }
    assert_eq!(
        request(second_job, json_preview, Some(collab.clone())).await["choice"]["id"],
        "mc-t-42"
    );
    assert!(request(second_job, files_preview, Some(collab.clone())).await["choice"].is_null());
    sqlx::query("UPDATE yandex_import_artist_cache SET completed_at=completed_at-? WHERE artist_key='unknown b'")
        .bind(2 * cache::REFRESH_INTERVAL).execute(&db).await.unwrap();
    assert!(request(second_job, json_preview, Some(collab)).await["choice"].is_null());
    // One week later the index persists. A listing refresh with identical cards
    // must not fetch any release tracklists or redo release-pair verification.
    let age = || async {
        sqlx::query("UPDATE yandex_import_artist_cache SET completed_at=completed_at-?,updated_at=updated_at-? WHERE artist_key='artist'")
            .bind(7 * cache::REFRESH_INTERVAL).bind(7 * cache::REFRESH_INTERVAL)
            .execute(&db).await.unwrap();
    };
    age().await;
    // Saving another artist no longer deletes completed stale indexes.
    cache::save(
        &db,
        &user,
        "another",
        &signature,
        &cache::Index::new("another".into(), vec![], false),
    )
    .await
    .unwrap();
    let (_, cached, due) = cache::load(&db, &user, "artist", &signature)
        .await
        .unwrap()
        .unwrap();
    assert!(due && cached.done());
    assert_eq!(cached.release_tracks.len(), 2);
    let fresh = request(second_job, second_preview, None).await;
    assert_eq!(fresh["done"], true);
    assert_eq!(fresh["releases_checked"], 2);
    assert_eq!(release_calls.load(Ordering::SeqCst), 2);
    // Only changed and new releases require fresh tracklists.
    age().await;
    stage.store(1, Ordering::SeqCst);
    let refreshing = request(second_job, second_preview, None).await;
    assert_eq!(refreshing["done"], false);
    assert_eq!(refreshing["releases_checked"], 1);
    assert_eq!(refreshing["releases_total"], 3);
    assert_eq!(
        request(second_job, second_preview, None).await["done"],
        true
    );
    assert_eq!(release_calls.load(Ordering::SeqCst), 4);
    let (_, cached, due) = cache::load(&db, &user, "artist", &signature)
        .await
        .unwrap()
        .unwrap();
    assert!(!due);
    assert_eq!(cached.release_tracks.len(), 3);
    assert_eq!(
        cached.release_tracks["mc-a-56"][0].album.as_deref(),
        Some("Renamed single")
    );
    // The old release disappears only after a successful listing; the new one
    // is also absent in this fixture, so no release refetch is required.
    age().await;
    stage.store(2, Ordering::SeqCst);
    assert_eq!(
        request(second_job, second_preview, None).await["done"],
        true
    );
    assert_eq!(release_calls.load(Ordering::SeqCst), 4);
    let (_, cached, _) = cache::load(&db, &user, "artist", &signature)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.release_tracks.len(), 1);
    assert!(cached.release_tracks.contains_key("mc-a-55"));
    age().await;
    stage.store(3, Ordering::SeqCst);
    assert_eq!(
        request(second_job, second_preview, None).await["done"],
        false
    );
    assert_eq!(
        request(second_job, second_preview, None).await["done"],
        true
    );
    assert_eq!(release_calls.load(Ordering::SeqCst), 5);
    let (_, cached, _) = cache::load(&db, &user, "artist", &signature)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.release_tracks["mc-a-55"].len(), 2);
    worker.abort();
}

mod migrations;
