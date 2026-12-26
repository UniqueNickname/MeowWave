//! Bounded cache of AI decisions; same shape as discovery_search_aliases.
use serde::de::DeserializeOwned;
use serde_json::Value;
use sqlx::SqlitePool;

use super::CACHE_TTL_MS;

tokio::task_local! { static FRESH_ANALYSIS: (); }

/// Skip previously cached decisions only inside an explicit manual analysis.
/// New decisions still replace their normal cache entries.
pub(crate) async fn fresh<F: std::future::Future>(work: F) -> F::Output {
    FRESH_ANALYSIS.scope((), work).await
}

pub(crate) async fn get<T: DeserializeOwned>(db: &SqlitePool, key: &str, now: i64) -> Option<T> {
    if FRESH_ANALYSIS.try_with(|_| ()).is_ok() {
        return None;
    }
    let payload = sqlx::query_scalar::<_, String>(
        "SELECT payload FROM ai_decisions WHERE cache_key=? AND expires_at>=? AND observed_at<=?",
    )
    .bind(key)
    .bind(now)
    .bind(now)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()?;
    serde_json::from_str(&payload).ok()
}

pub(crate) async fn put(db: &SqlitePool, key: &str, value: &Value, now: i64) {
    let Some(payload) = serde_json::to_string(value).ok() else {
        return;
    };
    if payload.len() > 65_536 {
        return;
    }
    let Ok(mut tx) = db.begin().await else {
        return;
    };
    if sqlx::query(
        "INSERT INTO ai_decisions VALUES (?,?,?,?)
         ON CONFLICT(cache_key) DO UPDATE SET payload=excluded.payload,
         observed_at=excluded.observed_at,expires_at=excluded.expires_at",
    )
    .bind(key)
    .bind(payload)
    .bind(now)
    .bind(now.saturating_add(CACHE_TTL_MS))
    .execute(&mut *tx)
    .await
    .is_err()
    {
        return;
    }
    let _ = sqlx::query("DELETE FROM ai_decisions WHERE expires_at<?")
        .bind(now)
        .execute(&mut *tx)
        .await;
    let _ = sqlx::query(
        "DELETE FROM ai_decisions WHERE cache_key IN
         (SELECT cache_key FROM ai_decisions ORDER BY observed_at DESC,cache_key DESC
          LIMIT -1 OFFSET 2048)",
    )
    .execute(&mut *tx)
    .await;
    let _ = tx.commit().await;
}
