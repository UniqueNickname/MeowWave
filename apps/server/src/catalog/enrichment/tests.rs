use super::*;
use serde_json::json;

#[tokio::test]
async fn queue_is_idempotent_and_does_not_modify_recording() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("test.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
            VALUES ('track','Track','track','unknown',0,1)",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    enqueue(&mut tx, "track").await.unwrap();
    enqueue(&mut tx, "track").await.unwrap();
    let row: (i64, String) = sqlx::query_as("SELECT count(*),min(status) FROM metadata_enrichment")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(row, (1, "pending".to_owned()));
    let title: String = sqlx::query_scalar("SELECT title FROM recordings WHERE id='track'")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(title, "Track");
}

async fn catalog() -> (tempfile::TempDir, std::sync::Arc<Catalog>) {
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("queue.sqlite"))
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision)
           VALUES('recording','Fixture','fixture',NULL,'unknown',0,1)",
    )
    .execute(&db)
    .await
    .unwrap();
    let (router, catalog) = crate::catalog::router(db, XChaCha20Poly1305::new(&[7; 32].into()));
    drop(router);
    (dir, catalog)
}

#[tokio::test]
async fn lease_is_shared_and_throttle_does_not_consume_an_attempt() {
    let (_dir, catalog) = catalog().await;
    let now = now_ms().unwrap();
    let mut tx = catalog
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .unwrap();
    let queued = request(&mut tx, "recording", now).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(queued.status, "pending");
    let (left, right) = tokio::join!(claim(&catalog, now), claim(&catalog, now));
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_ne!(left.is_some(), right.is_some());
    let (work, lease) = left.or(right).unwrap();
    let state = {
        let mut tx = catalog
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .unwrap();
        let state = request(&mut tx, "recording", now + 1).await.unwrap();
        tx.commit().await.unwrap();
        state
    };
    assert_eq!(state.next_attempt_at, lease);
    failure(
        &catalog,
        &work,
        lease,
        crate::metadata::MetadataError::RateLimited,
    )
    .await
    .unwrap();
    let row: (i64, String, i64) =
        sqlx::query_as("SELECT attempt,status,next_attempt_at FROM metadata_enrichment")
            .fetch_one(&catalog.database)
            .await
            .unwrap();
    assert_eq!((row.0, row.1), (0, "pending".into()));
    assert!(row.2 >= now + DEFER_MS);
    let (next, next_lease) = claim(&catalog, row.2).await.unwrap().unwrap();
    assert_ne!(next_lease, lease);
    finish(&catalog, &work, lease, "unmatched", None, None, true)
        .await
        .unwrap();
    finish(
        &catalog,
        &next,
        next_lease,
        "review",
        Some("[]".into()),
        None,
        true,
    )
    .await
    .unwrap();
    let done: (i64, String) = sqlx::query_as("SELECT attempt,status FROM metadata_enrichment")
        .fetch_one(&catalog.database)
        .await
        .unwrap();
    assert_eq!(done, (1, "review".into()));
    let mut tx = catalog.database.begin().await.unwrap();
    assert_eq!(
        request(&mut tx, "recording", now + 30_000)
            .await
            .unwrap()
            .status,
        "review"
    );
    assert_eq!(
        request(&mut tx, "recording", now + EXPLICIT_COOLDOWN_MS + 60_000)
            .await
            .unwrap()
            .status,
        "pending"
    );
}

#[tokio::test]
async fn exact_refresh_survives_provider_failure_and_uses_cached_fresh_payload() {
    use axum::{
        extract::State,
        http::{header, StatusCode},
        response::IntoResponse,
        routing::get,
        Json, Router,
    };
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let (_dir, mut catalog) = catalog().await;
    let db = catalog.database.clone();
    let mbid = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id)
         VALUES('musicbrainz','recording',?,'recording')",
    )
    .bind(mbid.to_string())
    .execute(&db)
    .await
    .unwrap();
    // The projection reads typed UUIDs on an applied mutation.
    let recording_id = uuid::Uuid::new_v4().to_string();
    // Use a distinct canonical row with the same human title; never match by title.
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
         VALUES(?,'Fixture','fixture','unknown',0,1)",
    )
    .bind(&recording_id)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("UPDATE catalog_external_ids SET recording_id=? WHERE external_id=?")
        .bind(&recording_id)
        .bind(mbid.to_string())
        .execute(&db)
        .await
        .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let route = format!("/recording/{mbid}");
    let app = Router::new().route(&route, get(move |State(calls): State<Arc<AtomicUsize>>| async move {
        if calls.fetch_add(1,Ordering::SeqCst)==0 {
            return (StatusCode::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER,"1")],"offline").into_response();
        }
        Json(json!({"id":mbid,"title":"Different provider title","length":123000,
                    "isrcs":["USABC2600001"],
                    "artist-credit":[{"name":"Verified","artist":{"id":uuid::Uuid::nil(),"name":"Verified"}}]})).into_response()
    })).with_state(calls.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Arc::get_mut(&mut catalog).unwrap().metadata = Some(
        crate::metadata::MusicBrainz::for_local_test(db.clone(), addr),
    );
    {
        let mut tx = db.begin().await.unwrap();
        request(&mut tx, &recording_id, now_ms().unwrap())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    process(&catalog).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let initial: (String, i64) = sqlx::query_as("SELECT status,attempt FROM metadata_enrichment")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(initial, ("pending".into(), 0));
    process(&catalog).await.unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "delay and upstream retry window stay effective"
    );
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(31)).await;
    tokio::time::resume();
    sqlx::query("UPDATE metadata_enrichment SET next_attempt_at=0")
        .execute(&db)
        .await
        .unwrap();
    process(&catalog).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let canonical: (String, Option<i64>, i64) =
        sqlx::query_as("SELECT title,duration_ms,revision FROM recordings WHERE id=?")
            .bind(&recording_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(canonical, ("Fixture".into(), Some(123000), 2));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM recordings WHERE id='recording' AND duration_ms IS NULL"
        )
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
    let state: (String, i64, i64) =
        sqlx::query_as("SELECT status,attempt,observed_revision FROM metadata_enrichment")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(state, ("verified".into(), 1, 2));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM metadata_evidence WHERE origin='musicbrainz' AND confidence=1"
        )
        .fetch_one(&db)
        .await
        .unwrap(),
        4
    );
    server.abort();
    let cached = catalog
        .metadata
        .as_ref()
        .unwrap()
        .recording(mbid)
        .await
        .unwrap();
    assert!(!cached.stale);
    assert!(cached.data.is_some());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
#[ignore = "opt-in synthetic enrichment benchmark; no provider contact"]
async fn benchmark_enrichment_local_path() {
    use std::time::Instant;
    let (_dir, catalog) = catalog().await;
    let now = now_ms().unwrap();
    let mut times = Vec::new();
    for i in 0..100 {
        let id = format!("fixture-{i}");
        sqlx::query(
            "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
             VALUES (?,'Fixture','fixture','unknown',0,1)",
        )
        .bind(&id)
        .execute(&catalog.database)
        .await
        .unwrap();

        let start = Instant::now();
        let mut tx = catalog
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .unwrap();
        assert_eq!(request(&mut tx, &id, now).await.unwrap().status, "pending");
        tx.commit().await.unwrap();
        let (work, lease) = claim(&catalog, now).await.unwrap().unwrap();
        finish(&catalog, &work, lease, "unmatched", None, None, true)
            .await
            .unwrap();
        times.push(start.elapsed().as_micros());
    }
    times.sort_unstable();
    println!(
        "enrichment_local_p50_us={} enrichment_local_p95_us={}",
        times[49], times[94]
    );
}

#[tokio::test]
async fn disabled_musicbrainz_does_not_claim_a_background_job() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("metadata.sqlite"))
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES(?,'Fixture','fixture','unknown',0,1)")
        .bind(&id).execute(&db).await.unwrap();
    let mut conn = db.acquire().await.unwrap();
    super::enqueue(&mut conn, &id).await.unwrap();
    drop(conn);
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"source":"musicbrainz","operation":"metadata","enabled":false,"priority":100}]"#)
        .execute(&db)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (router, mut catalog) = crate::catalog::router(
        db.clone(),
        <chacha20poly1305::XChaCha20Poly1305 as chacha20poly1305::KeyInit>::new(&[3; 32].into()),
    );
    drop(router);
    std::sync::Arc::get_mut(&mut catalog).unwrap().metadata = Some(
        crate::metadata::MusicBrainz::for_local_test(db.clone(), listener.local_addr().unwrap()),
    );
    super::process(&catalog).await.unwrap();
    let job: (String, i64, i64) = sqlx::query_as(
        "SELECT status, attempt, next_attempt_at FROM metadata_enrichment WHERE recording_id=?",
    )
    .bind(&id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(job, ("pending".into(), 0, 0));
}
