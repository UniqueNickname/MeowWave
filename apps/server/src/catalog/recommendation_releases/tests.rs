use super::*;

#[test]
fn prefers_an_official_original_edition() {
    let group = serde_json::from_value(serde_json::json!({
        "id": Uuid::new_v4(), "title": "Original", "primary-type": "EP",
        "first-release-date": "2026-12-11",
        "releases": [
            {"id": Uuid::new_v4(), "date": "2026-12-11", "status": "Bootleg"},
            {"id": Uuid::new_v4(), "date": "2026-12-12", "status": "Official"},
            {"id": Uuid::nil(), "date": "2026-12-11", "status": "Official"}
        ],
    }))
    .unwrap();
    let from = "2026-12-06".parse().unwrap();
    let today = "2026-12-12".parse().unwrap();
    assert_eq!(
        choose_edition(&group, from, today),
        Some(("2026-12-11".into(), Uuid::nil()))
    );
}

#[tokio::test]
async fn followed_artist_imports_a_new_verified_release_once_without_audio_rows() {
    use axum::{routing::get, Json, Router};
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("daily.sqlite"))
        .await
        .unwrap();
    crate::auth::bootstrap_admin(&db, "Owner", "synthetic test password")
        .await
        .unwrap();
    let artist = Uuid::new_v4();
    let artist_mbid = Uuid::new_v4();
    let release = Uuid::new_v4();
    let group = Uuid::new_v4();
    let rec = Uuid::new_v4();
    sqlx::query("INSERT INTO artists(id,name,sort_key,created_at) VALUES(?,'Fixture artist','fixture artist',1)")
        .bind(artist.to_string()).execute(&db).await.unwrap();
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,artist_id)
        VALUES('musicbrainz','artist',?,?)",
    )
    .bind(artist_mbid.to_string())
    .bind(artist.to_string())
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO followed_artists SELECT id,?,1,1,1 FROM users WHERE status='active'")
        .bind(artist.to_string())
        .execute(&db)
        .await
        .unwrap();
    let today = {
        let mut conn = db.acquire().await.unwrap();
        crate::recommendations::current_slots(&mut conn, now_ms().unwrap())
            .await
            .unwrap()
            .weekly
    };
    let first = today.clone();
    let counts = Arc::new(AtomicUsize::new(0));
    let groups = counts.clone();
    let editions = counts.clone();
    let app = Router::new()
        .route("/release-group", get(move || {
            let group_count = groups.clone();
            let date = today.clone();
            async move {
                group_count.fetch_add(1,Ordering::SeqCst);
                Json(json!({"release-groups":[{"id":group,"title":"Fixture group","primary-type":"Album","first-release-date":date,
                    "releases":[{"id":release,"date":date,"status":"Official"}]}]}))
            }
        }))
        .route(&format!("/release/{release}"), get(move || {
            let edition_count = editions.clone();
            let date = first.clone();
            async move {
                edition_count.fetch_add(1,Ordering::SeqCst);
                let credit = json!([{"name":"Fixture artist","artist":{"id":artist_mbid,"name":"Fixture artist"}}]);
                Json(json!({"id":release,"title":"Fixture release","status":"Official","date":date,"artist-credit":credit,
                    "release-group":{"id":group,"title":"Fixture group","primary-type":"Album","first-release-date":date},
                    "media":[{"position":1,"track-count":1,"tracks":[{"id":Uuid::new_v4(),"position":1,"number":"1",
                        "title":"Fixture recording","recording":{"id":rec,"title":"Fixture recording","artist-credit":credit}}]}]}))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (router, mut catalog) =
        crate::catalog::router(db.clone(), XChaCha20Poly1305::new(&[9; 32].into()));
    drop(router);
    Arc::get_mut(&mut catalog).unwrap().metadata = Some(
        crate::metadata::MusicBrainz::for_local_test(db.clone(), addr),
    );
    assert!(refresh(&catalog).await.unwrap());
    assert!(!refresh(&catalog).await.unwrap());
    assert_eq!(counts.load(Ordering::SeqCst), 2);
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM releases),(SELECT count(*) FROM release_tracks),
                (SELECT count(*) FROM recording_sources),(SELECT count(*) FROM audio_assets)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(counts, (1, 1, 0, 0));
    server.abort();
}
