//! Owner-scoped recommendation and playback history queries.

use std::collections::HashSet;

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

use super::{date_string, DAY_MS};

// Записи опубликованных снимков вида за последние слоты (кулдаун дневного микса).
pub(crate) async fn recent_run_ids(
    database: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slots: usize,
) -> Result<HashSet<String>, AuthFailure> {
    let ids = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_run_items
         WHERE run_id IN (
             SELECT id FROM recommendation_current_runs
             WHERE user_id = ? AND kind = ? AND state IN ('ready', 'partial')
             ORDER BY slot DESC LIMIT ?
         )",
    )
    .bind(user)
    .bind(kind)
    .bind(i64::try_from(slots).unwrap_or(i64::MAX))
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}

// Записи, выданные механизмом владельцу за последние `days` суток включительно
// (RECOMMENDATIONS.md: временные исключения ориентируются на выдачи механизма).
pub(crate) async fn recent_issuances(
    database: &mut SqliteConnection,
    user: &str,
    mechanism: &str,
    days: i64,
    now: i64,
) -> Result<HashSet<String>, AuthFailure> {
    let since = date_string(now.saturating_sub(days * DAY_MS));
    let ids = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = ? AND day >= ?",
    )
    .bind(user)
    .bind(mechanism)
    .bind(since)
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}

// Квалифицированно прослушанные записи за последние `window_ms`
// (RADIO.md: в норме исключаются слушавшиеся за 72 часа).
pub(crate) async fn recently_heard(
    database: &mut SqliteConnection,
    user: &str,
    window_ms: i64,
    now: i64,
) -> Result<HashSet<String>, AuthFailure> {
    let ids = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM playback_attempts
         WHERE user_id = ? AND qualified = 1 AND started_at >= ?",
    )
    .bind(user)
    .bind(now.saturating_sub(window_ms))
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}
