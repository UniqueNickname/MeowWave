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
    use axum::{extract::Path, routing::get, Json, Router};
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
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
    let new_release = Uuid::new_v4();
    let new_group = Uuid::new_v4();
    let new_rec = Uuid::new_v4();
    let new_available = Arc::new(AtomicBool::new(false));
    let available = new_available.clone();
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
    let now = now_ms().unwrap();
    let pass = {
        let mut conn = db.acquire().await.unwrap();
        let slots = crate::recommendations::current_slots(&mut conn, now)
            .await
            .unwrap();
        ReleasePass {
            slot: slots.weekly,
            next_at: slots.weekly_next_at,
            started_at: now,
            manual: false,
        }
    };
    let today = pass.slot.clone();
    let first = today.clone();
    let counts = Arc::new(AtomicUsize::new(0));
    let groups = counts.clone();
    let editions = counts.clone();
    let app = Router::new()
        .route("/release-group", get(move || {
            let group_count = groups.clone();
            let date = today.clone();
            let available = available.clone();
            async move {
                group_count.fetch_add(1,Ordering::SeqCst);
                let mut results = vec![json!({"id":group,"title":"Fixture group","primary-type":"Album","first-release-date":date,
                    "releases":[{"id":release,"date":date,"status":"Official"}]})];
                if available.load(Ordering::SeqCst) {
                    results.push(json!({"id":new_group,"title":"New fixture group","primary-type":"Album","first-release-date":date,
                        "releases":[{"id":new_release,"date":date,"status":"Official"}]}));
                }
                Json(json!({"release-groups":results}))
            }
        }))
        .route("/release/{id}", get(move |Path(id): Path<Uuid>| {
            let edition_count = editions.clone();
            let date = first.clone();
            async move {
                edition_count.fetch_add(1,Ordering::SeqCst);
                assert!(id == release || id == new_release);
                let (release, group, rec, title) = if id == new_release {
                    (new_release, new_group, new_rec, "Second fixture")
                } else {
                    (release, group, rec, "First fixture")
                };
                let credit = json!([{"name":"Fixture artist","artist":{"id":artist_mbid,"name":"Fixture artist"}}]);
                Json(json!({"id":release,"title":title,"status":"Official","date":date,"artist-credit":credit,
                    "release-group":{"id":group,"title":title,"primary-type":"Album","first-release-date":date},
                    "media":[{"position":1,"track-count":1,"tracks":[{"id":Uuid::new_v4(),"position":1,"number":"1",
                        "title":title,"recording":{"id":rec,"title":title,"artist-credit":credit}}]}]}))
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
    assert!(refresh(&catalog, &pass).await.unwrap());
    assert!(!refresh(&catalog, &pass).await.unwrap());
    assert_eq!(counts.load(Ordering::SeqCst), 2);
    let user: String = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&db)
        .await
        .unwrap();
    let account = crate::auth::ActiveAccount {
        user_id: user.clone(),
        device_id: Uuid::nil().to_string(),
        role: "user".into(),
        desktop_authorized: false,
    };
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    crate::recommendations::ensure_scheduled_runs(
        &mut tx,
        &account,
        crate::recommendations::CollectionKind::WeeklyReleases,
        now_ms().unwrap(),
        1,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // A provider adds another release after the automatic snapshot, within
    // the same calendar slot. Expire the fixture cache as its normal TTL would.
    new_available.store(true, Ordering::SeqCst);
    sqlx::query("DELETE FROM metadata_provider_cache")
        .execute(&db)
        .await
        .unwrap();
    let manual = ReleasePass {
        slot: pass.slot.clone(),
        next_at: pass.next_at,
        started_at: now_ms().unwrap() + 1,
        manual: true,
    };
    assert!(refresh(&catalog, &manual).await.unwrap());
    assert!(!refresh(&catalog, &manual).await.unwrap());
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM releases),(SELECT count(*) FROM release_tracks),
                (SELECT count(*) FROM recording_sources),(SELECT count(*) FROM audio_assets)",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(counts, (2, 2, 0, 0));
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    crate::recommendations::ensure_scheduled_runs(
        &mut tx,
        &account,
        crate::recommendations::CollectionKind::WeeklyReleases,
        now_ms().unwrap(),
        2,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let generations: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT r.generation_revision,count(i.recording_id)
         FROM recommendation_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         WHERE r.kind='weekly_releases' AND r.user_id=?
         GROUP BY r.generation_revision ORDER BY r.generation_revision",
    )
    .bind(user)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(generations, [(1, 1), (2, 2)]);
    server.abort();
}
