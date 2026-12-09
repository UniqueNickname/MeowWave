use super::fixtures::{
    add_embedding_model, add_embedding_recording, add_embedding_vector, job_status,
};
use crate::config::ServerConfig;
use crate::scheduler::analyzer::SyntheticAnalyzer;
use crate::scheduler::{clock, embedding, poll};

fn config() -> ServerConfig {
    ServerConfig {
        embedding_cpu_time_ms: 2000,
        embedding_memory_bytes: 64 * 1024 * 1024,
        embedding_concurrent_analyses: 1,
        embedding_enqueue_rate_per_minute: 10,
    }
}

#[tokio::test]
async fn production_poller_never_fabricates_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&db, "model-1", "1").await;
    add_embedding_recording(&db, "rec-x").await;
    poll(&db, &config()).await.unwrap();
    poll(&db, &config()).await.unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'embedding_analysis'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        job_status(&db, embedding::EMBEDDING_JOB_KIND).await.0,
        "queued"
    );
    add_embedding_vector(&db, "rec-x", "model-1", "1").await;
    poll(&db, &config()).await.unwrap();
    assert_eq!(
        job_status(&db, embedding::EMBEDDING_JOB_KIND).await.0,
        "succeeded"
    );
}

#[tokio::test]
async fn missing_versions_and_rate_budget_are_per_job() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&db, "model-1", "1").await;
    add_embedding_model(&db, "model-2", "2:next").await;
    add_embedding_recording(&db, "rec-x").await;
    add_embedding_recording(&db, "rec-y").await;
    add_embedding_vector(&db, "rec-x", "model-1", "1").await;
    let mut cfg = config();
    cfg.embedding_enqueue_rate_per_minute = 1;
    let now = clock().unwrap();
    embedding::enqueue(&db, &cfg, now).await.unwrap();
    embedding::enqueue(&db, &cfg, now + 15_000).await.unwrap();
    let slots: Vec<(String, String)> =
        sqlx::query_as("SELECT scope, slot FROM jobs WHERE kind = 'embedding_analysis'")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(
        slots,
        vec![("rec-x".to_owned(), "7:model-2:6:2:next".to_owned())]
    );
    embedding::enqueue(&db, &cfg, now + 60_001).await.unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = 'embedding_analysis'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn one_live_lease_and_expired_fence_cannot_publish() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&db, "model-1", "1").await;
    add_embedding_recording(&db, "rec-x").await;
    add_embedding_recording(&db, "rec-y").await;
    let cfg = config();
    let now = clock().unwrap();
    embedding::enqueue(&db, &cfg, now).await.unwrap();
    let first = embedding::claim(&db, &cfg, now).await.unwrap().unwrap();
    assert!(embedding::claim(&db, &cfg, now).await.unwrap().is_none());
    sqlx::query("UPDATE jobs SET lease_until = 0 WHERE id = ?")
        .bind(&first.id)
        .execute(&db)
        .await
        .unwrap();
    embedding::process(&db, &cfg, &first, &SyntheticAnalyzer, || {
        panic!("expired lease must not fetch audio")
    })
    .await
    .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let next = embedding::claim(&db, &cfg, now).await.unwrap().unwrap();
    embedding::process(&db, &cfg, &next, &SyntheticAnalyzer, || vec![1, 2, 3, 4])
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn cache_hit_avoids_audio_and_failure_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_embedding_model(&db, "model-1", "1").await;
    add_embedding_recording(&db, "rec-x").await;
    let cfg = config();
    let now = clock().unwrap();
    embedding::enqueue(&db, &cfg, now).await.unwrap();
    let job = embedding::claim(&db, &cfg, now).await.unwrap().unwrap();
    assert!(
        embedding::process(&db, &cfg, &job, &SyntheticAnalyzer, Vec::new)
            .await
            .is_err()
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    add_embedding_vector(&db, "rec-x", "model-1", "1").await;
    embedding::process(&db, &cfg, &job, &SyntheticAnalyzer, || {
        panic!("cache must precede audio")
    })
    .await
    .unwrap();
    assert_eq!(
        job_status(&db, embedding::EMBEDDING_JOB_KIND).await.0,
        "succeeded"
    );
}
