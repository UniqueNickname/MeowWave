use super::*;
use crate::recommendations::pipeline::embedding_scoring::decode;
use sqlx::{sqlite::SqliteConnectOptions, Connection, Row};

async fn corpus(db: &mut SqliteConnection, count: i64, dim: usize) {
    sqlx::raw_sql(
        "CREATE TABLE recordings (id TEXT PRIMARY KEY, merged_to TEXT);
         CREATE TABLE embedding_models (id TEXT, version TEXT, dim INTEGER, status TEXT);
         CREATE TABLE embeddings (recording_id TEXT, model_id TEXT, version TEXT, dim INTEGER,
                                  vector BLOB, trust INTEGER, PRIMARY KEY(recording_id,model_id,version));
         CREATE INDEX embeddings_verified_model_idx
           ON embeddings(model_id,version,recording_id) WHERE trust=1;
         CREATE TABLE recommendation_credits (recording_id TEXT, artist_id TEXT, role TEXT);
         CREATE INDEX credited_tracks ON recommendation_credits(recording_id,role,artist_id);
         CREATE TABLE disliked_artists (user_id TEXT, artist_id TEXT, PRIMARY KEY(user_id,artist_id));",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    let dims = dim as i64;
    sqlx::query(
        "INSERT INTO embedding_models VALUES ('m','1',?1,'allowed'),('m','2',?1,'disabled')",
    )
    .bind(dims)
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<?)
         INSERT INTO recordings SELECT printf('track%06d',i),NULL FROM n",
    )
    .bind(count)
    .execute(&mut *db)
    .await
    .unwrap();
    let vector = |a: f32, b: f32| {
        let mut values = vec![0.0_f32; dim];
        values[0] = a;
        values[1] = b;
        values
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()
    };
    sqlx::query(
        "INSERT INTO embeddings
         SELECT id,'m','1',?1, CASE WHEN id=printf('track%06d',?2) THEN ?3
             WHEN CAST(substr(id,6) AS INTEGER)%13=0 THEN ?4
             WHEN CAST(substr(id,6) AS INTEGER)%5=0 THEN ?5 ELSE ?6 END, 1 FROM recordings",
    )
    .bind(dims)
    .bind(count)
    .bind(vector(1.0, 0.0))
    .bind(vector(0.25, 1.0))
    .bind(vector(0.25, 0.65))
    .bind(vector(0.45, 0.8))
    .execute(db)
    .await
    .unwrap();
}

fn profile(dim: usize) -> ModelProfile {
    let mut a = vec![0.0; dim];
    let mut b = vec![0.0; dim];
    a[0] = 1.0;
    b[0] = 0.25;
    b[1] = 1.0;
    ModelProfile {
        model: "m".into(),
        version: "1".into(),
        dim,
        centroids: vec![a, b],
    }
}

fn budget() -> Instant {
    Instant::now() + Duration::from_secs(30)
}

#[tokio::test]
async fn finds_the_last_candidate_and_respects_trust_aliases_owners_and_ties() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    corpus(&mut db, 2_611, 4).await;
    let p = profile(4);
    let excluded = HashSet::from(["track000026"]);
    sqlx::raw_sql(
        "UPDATE embeddings SET trust=0 WHERE recording_id='track000013';
         UPDATE recordings SET merged_to='track000065' WHERE id='track000039';
         INSERT INTO recommendation_credits VALUES ('track000052','blocked','credited');
         INSERT INTO disliked_artists VALUES ('listener','blocked');",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let Nearest::Complete(actual) = exact(&mut db, &p, &excluded, Some("listener"), budget())
        .await
        .unwrap()
    else {
        panic!("complete");
    };
    // Independent exhaustive ordering over a small fixture. Compare all 200,
    // not just the existence of one high-scoring result.
    let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
        "SELECT recording_id,vector FROM embeddings WHERE trust=1 ORDER BY recording_id",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    let mut oracle = rows
        .into_iter()
        .filter(|(id, _)| !["track000026", "track000039", "track000052"].contains(&id.as_str()))
        .map(|(id, v)| (p.similarity(&decode(&v, p.dim).unwrap()).unwrap(), id))
        .collect::<Vec<_>>();
    oracle.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let expected = oracle
        .into_iter()
        .take(TOP_K)
        .map(|(_, id)| id)
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    assert!(actual.iter().any(|id| id == "track002611"));

    // Trust/version/merge updates are visible on the next scan without rebuilding an index.
    sqlx::raw_sql(
        "UPDATE embedding_models SET status='disabled' WHERE version='1';
                   UPDATE embedding_models SET status='allowed' WHERE version='2';",
    )
    .execute(&mut db)
    .await
    .unwrap();
    assert_eq!(
        exact(&mut db, &p, &excluded, None, budget()).await.unwrap(),
        Nearest::Complete(vec![])
    );
    sqlx::raw_sql(
        "UPDATE embedding_models SET status='allowed' WHERE version='1';
                   UPDATE embeddings SET trust=0 WHERE recording_id='track002611';",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let Nearest::Complete(revoked) = exact(&mut db, &p, &excluded, Some("other-user"), budget())
        .await
        .unwrap()
    else {
        panic!("complete after revocation");
    };
    assert!(revoked.iter().any(|id| id == "track000052"));
    assert!(!revoked.iter().any(|id| id == "track002611"));

    sqlx::query("UPDATE embeddings SET version='2' WHERE recording_id='track002600'")
        .execute(&mut db)
        .await
        .unwrap();
    let mut new_profile = profile(4);
    new_profile.version = "2".to_owned();
    assert_eq!(
        exact(&mut db, &new_profile, &excluded, None, budget())
            .await
            .unwrap(),
        Nearest::Complete(vec!["track002600".to_owned()])
    );

    let plan = format!("EXPLAIN QUERY PLAN {PAGE_SQL}");
    let steps = sqlx::query(sqlx::AssertSqlSafe(plan))
        .bind("m")
        .bind("1")
        .bind(4)
        .bind("")
        .bind("listener")
        .bind(250)
        .fetch_all(&mut db)
        .await
        .unwrap();
    let details = steps
        .iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect::<Vec<_>>();
    assert!(
        details
            .iter()
            .any(|r| r.contains("embeddings_verified_model_idx")),
        "{details:?}"
    );
    // The final sort is bounded by the materialized key page.
}

#[tokio::test]
async fn deadline_returns_no_prefix_and_cancellation_releases_capacity() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    corpus(&mut db, 2_600, 4).await;
    let p = profile(4);
    let excluded = HashSet::new();
    assert_eq!(
        exact(&mut db, &p, &excluded, None, Instant::now())
            .await
            .unwrap(),
        Nearest::Fallback(FallbackReason::Deadline)
    );
    let slots = Semaphore::new(1);
    {
        let mut read = std::pin::pin!(guarded(&slots, &mut db, &p, &excluded, None));
        std::future::poll_fn(|cx| {
            use std::future::Future;
            assert!(read.as_mut().poll(cx).is_pending());
            assert_eq!(slots.available_permits(), 0);
            std::task::Poll::Ready(())
        })
        .await;
        let mut other = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        assert_eq!(
            guarded(&slots, &mut other, &p, &excluded, None)
                .await
                .unwrap(),
            Nearest::Fallback(FallbackReason::Busy)
        );
    }
    assert_eq!(slots.available_permits(), 1);
}

#[tokio::test]
#[ignore = "512-dimensional latency and memory measurement; run manually"]
async fn benchmark_exact_sqlite_scan_1k_10k_100k() {
    const DIMS: usize = 512;
    for count in [1_000, 10_000, 100_000] {
        let dir = tempfile::tempdir().unwrap();
        let opts = SqliteConnectOptions::new()
            .filename(dir.path().join("vectors.sqlite"))
            .create_if_missing(true);
        let mut db = SqliteConnection::connect_with(&opts).await.unwrap();
        corpus(&mut db, count, DIMS).await;
        let p = profile(DIMS);
        let excluded = HashSet::new();
        let scores = [(1.0_f32, 0.0_f32), (0.25, 1.0), (0.25, 0.65), (0.45, 0.8)].map(|(a, b)| {
            let mut raw = vec![0_f32; DIMS];
            raw[0] = a;
            raw[1] = b;
            let blob = raw
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>();
            p.similarity(&decode(&blob, DIMS).unwrap()).unwrap()
        });
        // Sort the complete fixture independently of the paged heap.
        let mut oracle = (1..=count)
            .map(|i| {
                let class = if i == count {
                    0
                } else if i % 13 == 0 {
                    1
                } else if i % 5 == 0 {
                    2
                } else {
                    3
                };
                (scores[class], i)
            })
            .collect::<Vec<_>>();
        oracle.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let expected = oracle
            .into_iter()
            .take(TOP_K)
            .map(|(_, i)| format!("track{i:06}"))
            .collect::<Vec<_>>();
        let mut ms = Vec::new();
        for _ in 0..7 {
            let start = std::time::Instant::now();
            let Nearest::Complete(ids) =
                exact(&mut db, &p, &excluded, None, budget()).await.unwrap()
            else {
                panic!("complete benchmark");
            };
            ms.push(start.elapsed().as_secs_f64() * 1000.0);
            assert_eq!(ids, expected);
        }
        ms.sort_by(f64::total_cmp);
        println!("rows={count} dim={DIMS} p50_ms={:.2} p95_ms={:.2} recall@{TOP_K}=1.0 scan_blob_bytes={}", ms[ms.len()/2], ms[ms.len()-1], count * DIMS as i64 * 4);
    }
}

#[tokio::test]
async fn per_direction_scan_preserves_a_small_cluster_with_a_separate_budget() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    corpus(&mut db, 2_611, 4).await;
    let p = profile(4);
    let groups = scan(
        &mut db,
        &p,
        &HashSet::new(),
        Some("listener"),
        budget(),
        true,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0][0], "track002611");
    assert_eq!(groups[1][0], "track000013");
    let combined = exact(&mut db, &p, &HashSet::new(), None, budget())
        .await
        .unwrap();
    let Nearest::Complete(combined) = combined else {
        panic!("fixture search must finish")
    };
    assert!(
        !combined.contains(&groups[0][1]),
        "shared baseline starves the smaller direction"
    );
}
