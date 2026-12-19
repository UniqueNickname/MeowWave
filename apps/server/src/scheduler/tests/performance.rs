//! Opt-in benchmark of the real recommendation and authenticated catalog paths.
//! All music metadata and vectors are generated in a temporary local database.
use std::{net::SocketAddr, path::Path, time::Instant};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

use crate::{auth::ActiveAccount, recommendations::CollectionKind, scheduler::clock};

const DIM: usize = 512;
const NAME: &str = "Synthetic benchmark owner";
const PASSWORD: &str = "local synthetic benchmark only";
const FIRST: &str = "00000000-0000-4000-8000-000000000001";

async fn call(app: &Router, path: &str, token: Option<&str>, body: Option<Value>) -> Value {
    let mut request = if body.is_some() {
        Request::post(path)
    } else {
        Request::get(path)
    };
    request = request.extension(ConnectInfo(
        "127.0.0.1:51234".parse::<SocketAddr>().unwrap(),
    ));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    };
    let response = app.clone().oneshot(request.unwrap()).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "{path}: {}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice(&body).unwrap()
}

fn vector(first: f32, second: f32) -> Vec<u8> {
    let mut v = vec![0.0_f32; DIM];
    v[0] = first;
    v[1] = second;
    v.into_iter().flat_map(f32::to_le_bytes).collect()
}

async fn seed(db: &SqlitePool, owner: &str, records: i64, vectors: i64, now: i64) {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<?1)
         INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision)
         SELECT printf('00000000-0000-4000-8000-%012d',i), printf('Synthetic track %d',i),
                printf('synthetic track %d',i), 180000, 'master', ?2-i, 1 FROM n",
    )
    .bind(records)
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::raw_sql(
        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<63)
         INSERT INTO artists(id,name,sort_key,created_at)
         SELECT printf('00000001-0000-4000-8000-%012d',i), 'Synthetic artist '||i, 'artist '||i, 0 FROM n;
         INSERT INTO recording_credits(recording_id,position,artist_id,role)
         SELECT id,0,printf('00000001-0000-4000-8000-%012d',CAST(substr(id,25) AS INTEGER)%64),'credited' FROM recordings;
         INSERT INTO recording_tags(recording_id,tag,weight)
         SELECT id,CASE CAST(substr(id,25) AS INTEGER)%3
                     WHEN 0 THEN 'rock' WHEN 1 THEN 'pop' ELSE 'jazz' END,1 FROM recordings;
         INSERT INTO embedding_models(id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES ('synthetic-model','synthetic-vectors','bench',512,'{}',printf('%064d',1),'allowed','synthetic',0,0);",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO embeddings(recording_id,model_id,version,dim,vector,checksum,provenance,created_at,trust)
         SELECT id,'synthetic-model','bench',512,
              CASE CAST(substr(id,25) AS INTEGER)%4 WHEN 0 THEN ?1 WHEN 1 THEN ?2
                   WHEN 2 THEN ?3 ELSE ?4 END, printf('%064d',CAST(substr(id,25) AS INTEGER)),
              'synthetic',0,1 FROM recordings WHERE CAST(substr(id,25) AS INTEGER)<=?5",
    )
    .bind(vector(1.0, 0.0))
    .bind(vector(0.96, 0.28))
    .bind(vector(0.8, 0.6))
    .bind(vector(0.6, 0.8))
    .bind(vectors)
    .execute(&mut *tx)
    .await
    .unwrap();
    let week = crate::recommendations::current_slots(&mut tx, now)
        .await
        .unwrap()
        .weekly;
    sqlx::query(
        "INSERT INTO release_groups(id,title,sort_key,type,first_date,date_precision,created_at)
         SELECT '00000002-0000-4000-8000-'||substr(id,25),title,sort_key,'single',?1,'day',?2 FROM recordings ORDER BY id LIMIT 64",
    )
    .bind(&week)
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO releases(id,group_id,title,release_date,date_precision,revision)
         SELECT '00000003-0000-4000-8000-'||substr(id,25),id,title,first_date,'day',1 FROM release_groups;
         INSERT INTO release_tracks(release_id,disc,position,recording_id)
         SELECT id,1,1,'00000000-0000-4000-8000-'||substr(id,25) FROM releases;
         INSERT INTO artist_tags(artist_id,tag,weight)
         SELECT id,CASE CAST(substr(id,25) AS INTEGER)%3
                     WHEN 0 THEN 'rock' WHEN 1 THEN 'pop' ELSE 'jazz' END,1 FROM artists;",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO likes(user_id,entity_id,active,version,changed_at)
         SELECT ?1,id,1,1,?2 FROM recordings ORDER BY id LIMIT 16",
    )
    .bind(owner)
    .bind(now)
    .execute(&mut *tx)
    .await
    .unwrap();
    if let Some(snapshot_rows) = snapshot_rows() {
        sqlx::query(
            "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
             SELECT 'spotify','recording',printf('T%021d',CAST(substr(id,25) AS INTEGER)),id,1
             FROM recordings WHERE CAST(substr(id,25) AS INTEGER)<=?",
        )
        .bind(snapshot_rows)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    sqlx::raw_sql("PRAGMA wal_checkpoint(TRUNCATE); ANALYZE;")
        .execute(db)
        .await
        .unwrap();
}

async fn setup(
    root: &Path,
    records: i64,
    vectors: i64,
) -> (SqlitePool, Router, ActiveAccount, String) {
    let db = crate::open_database(&root.join("benchmark.sqlite"))
        .await
        .unwrap();
    crate::auth::bootstrap_admin(&db, NAME, PASSWORD)
        .await
        .unwrap();
    let user_id: String = sqlx::query_scalar("SELECT id FROM users WHERE role='admin'")
        .fetch_one(&db)
        .await
        .unwrap();
    let device = Uuid::new_v4();
    seed(&db, &user_id, records, vectors, clock().unwrap()).await;
    let app = crate::auth::auth_router(db.clone(), &root.join("signing-key"))
        .await
        .unwrap();
    let session = call(&app, "/v1/auth/login", None, Some(json!({
        "username": NAME, "password": PASSWORD, "device": {"id":device,"name":"synthetic","platform":"windows"},
    })))
    .await;
    let token = session["access_token"].as_str().unwrap().to_owned();
    let started = Instant::now();
    call(&app, "/v1/me/taste/profile", Some(&token), None).await;
    let model_count: i64 = sqlx::query_scalar(
        "SELECT coalesce(json_array_length(profile,'$.models'),0) FROM taste_profiles WHERE user_id=?",
    )
    .bind(&user_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert!(
        model_count > 0,
        "synthetic profile must admit real vector scoring"
    );
    println!(
        "profile records={records} vectors={vectors} cold_ms={:.3} models={model_count}",
        ms(started)
    );
    (
        db,
        app,
        ActiveAccount {
            user_id,
            device_id: device.to_string(),
            role: "admin".into(),
        },
        token,
    )
}

fn snapshot_rows() -> Option<i64> {
    std::env::var("MEOWWAVE_BENCH_CATALOG_ROWS")
        .ok()
        .and_then(|value| value.parse::<i64>().ok())
        .filter(|value| (1..=250_000).contains(value))
}

#[path = "performance_scheduler.rs"]
mod pressure;

fn ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn percentile(values: &mut [f64], pct: usize) -> f64 {
    values.sort_by(f64::total_cmp);
    values[(values.len() * pct).div_ceil(100).saturating_sub(1)]
}

async fn api_samples(app: &Router, token: &str, attempts: usize) -> Vec<f64> {
    let path = format!("/v1/catalog/recordings/{FIRST}");
    let mut samples = Vec::with_capacity(attempts);
    for _ in 0..attempts {
        let start = Instant::now();
        let track = call(app, &path, Some(token), None).await;
        assert_eq!(track["id"], FIRST);
        samples.push(ms(start));
    }
    samples
}

async fn generate(
    db: &SqlitePool,
    account: &ActiveAccount,
    kind: CollectionKind,
    revision: i64,
) -> (f64, f64, f64) {
    let now = clock().unwrap();
    let mut read = db.begin().await.unwrap();
    let start = Instant::now();
    let run =
        crate::recommendations::prepare_scheduled_standard(&mut read, account, kind, now, revision)
            .await
            .unwrap();
    read.commit().await.unwrap();
    let preparation = ms(start);

    let start = Instant::now();
    let mut write = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let wait = ms(start);
    let start = Instant::now();
    run.publish_detached(&mut write, &account.user_id, revision, now)
        .await
        .unwrap();
    write.commit().await.unwrap();
    (preparation, wait, ms(start))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run explicitly; creates up to 100k local 512-dimensional vectors"]
async fn benchmark_recommendation_pipeline() {
    let sizes: &[i64] = if std::env::var_os("MEOWWAVE_BENCH_SMOKE").is_some() {
        &[1_000]
    } else {
        &[1_000, 10_000, 100_000]
    };
    for &vectors in sizes {
        let records = vectors + vectors / 4;
        let directory = tempfile::tempdir().unwrap();
        let (db, app, account, token) = setup(directory.path(), records, vectors).await;
        let mut idle = api_samples(&app, &token, 25).await;
        let snapshots = crate::scheduler::runtime::snapshot_pool(&db);
        for (name, kind) in [
            ("daily_mix", CollectionKind::DailyMix),
            ("weekly_releases", CollectionKind::WeeklyReleases),
            ("thematic", CollectionKind::Thematic),
        ] {
            let mut preparation = Vec::new();
            let mut waits = Vec::new();
            let mut publication = Vec::new();
            let mut loaded_api = Vec::new();
            for revision in 2..=6 {
                let ((prep, wait, publish), mut samples) = tokio::join!(
                    generate(&snapshots, &account, kind, revision),
                    api_samples(&app, &token, 25),
                );
                preparation.push(prep);
                waits.push(wait);
                publication.push(publish);
                loaded_api.append(&mut samples);
            }
            let published_rows: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM recommendation_run_items i JOIN recommendation_runs r ON r.id=i.run_id
                 WHERE r.user_id=? AND r.generation_revision=6 AND r.kind=?",
            )
            .bind(&account.user_id)
            .bind(name)
            .fetch_one(&db)
            .await
            .unwrap();
            assert!(published_rows > 0, "{name}: no benchmark rows published");
            let (status, requested, context_rows): (String, Option<i64>, Option<i64>) = sqlx::query_as(
                "SELECT json_extract(generation_evidence,'$.catalog.status'),
                        json_extract(generation_evidence,'$.catalog.requested'),
                        json_extract(generation_evidence,'$.catalog.artist_context_rows')
                   FROM recommendation_runs WHERE user_id=? AND generation_revision=6 AND kind=? LIMIT 1",
            )
            .bind(&account.user_id)
            .bind(name)
            .fetch_one(&db)
            .await
            .unwrap();
            if snapshot_rows().is_some_and(|rows| rows >= records) {
                assert_eq!(
                    status, "observed",
                    "{name}: synthetic snapshot was not read"
                );
            }
            assert!(requested.unwrap_or(0) <= 32);
            assert!(context_rows.unwrap_or(0) <= 64);
            println!("catalog={status} kind={name} records={records} feature_requests={requested:?} artist_context_rows={context_rows:?}");
            let first_preparation = preparation[0];
            println!(
                "kind={name} records={records} vectors={vectors} rows={published_rows} first_prep_ms={:.3} prep_p95_ms={:.3} sqlite_begin_p95_ms={:.3} publish_p95_ms={:.3} idle_api_p95_ms={:.3} loaded_api_p95_ms={:.3}",
                first_preparation, percentile(&mut preparation,95),percentile(&mut waits,95),
                percentile(&mut publication,95),percentile(&mut idle,95),percentile(&mut loaded_api,95)
            );
        }
        let bytes = std::fs::metadata(directory.path().join("benchmark.sqlite"))
            .unwrap()
            .len();
        println!("disk records={records} vectors={vectors} main_db_bytes={bytes}");
    }
}
