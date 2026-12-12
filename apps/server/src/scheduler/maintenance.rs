use sqlx::SqlitePool;

use super::queue;

const KIND: &str = "recommendation_maintenance";
const HOUR: i64 = 3_600_000;
const STALE_METADATA: i64 = 30 * 24 * HOUR;

pub(super) async fn poll(db: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    let slot = (now / HOUR).to_string();
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (lower(hex(randomblob(16))), ?, 'global', ?, 'queued', ?3, ?3)
         ON CONFLICT(kind, scope, slot) DO NOTHING",
    )
    .bind(KIND)
    .bind(&slot)
    .bind(now)
    .execute(db)
    .await?;
    let Some(job) = queue::claim_global(db, now, KIND).await? else {
        return Ok(());
    };
    if process(db, &job, now).await.is_err() {
        queue::retry(db, &job, now, "RECOMMENDATION_MAINTENANCE_FAILED").await?;
    }
    Ok(())
}

async fn process(db: &SqlitePool, job: &queue::Claimed, now: i64) -> Result<(), sqlx::Error> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if !queue::owns_lease(&mut tx, job, now).await? {
        return tx.commit().await;
    }
    sqlx::query(
        "DELETE FROM recommendation_streams WHERE id IN (
            SELECT id FROM recommendation_streams WHERE expires_at <= ? ORDER BY expires_at, id LIMIT 256
         )",
    )
    .bind(now).execute(&mut *tx).await?;
    sqlx::query(
        "DELETE FROM metadata_provider_cache WHERE rowid IN (
            SELECT rowid FROM metadata_provider_cache WHERE expires_at < ?
            ORDER BY expires_at LIMIT 256
         )",
    )
    .bind(now - STALE_METADATA)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM jobs WHERE kind = ? AND status = 'succeeded' AND scheduled_at < ?")
        .bind(KIND)
        .bind(now - 24 * HOUR)
        .execute(&mut *tx)
        .await?;
    queue::complete(&mut tx, job, now).await?;
    tx.commit().await
}
