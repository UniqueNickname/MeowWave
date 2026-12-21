//! Explicit metadata-only admission. No availability or observation grants audio work.
use sqlx::SqliteConnection;

use super::plan;
use crate::auth::{now_ms, ActiveAccount, AuthFailure};

pub(crate) async fn set_policy(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    generation: i64,
    enabled: bool,
) -> Result<bool, AuthFailure> {
    if generation <= 0 {
        return Err(AuthFailure::Validation);
    }
    let previous: Option<(i64, bool)> = sqlx::query_as(
        "SELECT generation,enabled FROM storage_liked_policy WHERE user_id=? AND device_id=?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .fetch_optional(&mut *db)
    .await?;
    if let Some((latest, active)) = previous {
        if generation == latest && enabled != active {
            return Err(AuthFailure::SyncConflict);
        }
        if generation <= latest {
            return Ok(false);
        }
    }
    sqlx::query(
        "INSERT INTO storage_liked_policy VALUES(?,?,?,?)
         ON CONFLICT(user_id,device_id) DO UPDATE SET
         generation=excluded.generation, enabled=excluded.enabled",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(generation)
    .bind(enabled)
    .execute(&mut *db)
    .await?;
    plan::fence_unpermitted(db).await?;
    Ok(true)
}

pub(crate) async fn request(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    liked_generation: Option<i64>,
) -> Result<bool, AuthFailure> {
    let canonical: String = sqlx::query_scalar(
        "WITH RECURSIVE target(id) AS (
             SELECT ?1 UNION SELECT r.merged_to FROM recordings r JOIN target t ON r.id=t.id
             WHERE r.merged_to IS NOT NULL
         )
         SELECT r.id FROM recordings r JOIN target t ON r.id=t.id WHERE r.merged_to IS NULL",
    )
    .bind(recording)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(AuthFailure::TrackNotFound)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let changed = if let Some(generation) = liked_generation {
        sqlx::query(
            "INSERT INTO storage_liked_requests (user_id,device_id,recording_id,generation,created_at)
             SELECT user_id,device_id,?3,generation,?5 FROM storage_liked_policy
             WHERE user_id=?1 AND device_id=?2 AND generation=?4 AND enabled=1
             ON CONFLICT(user_id,device_id,recording_id) DO UPDATE SET
               generation=excluded.generation,created_at=excluded.created_at
             WHERE storage_liked_requests.generation<>excluded.generation",
        )
        .bind(&account.user_id)
        .bind(&account.device_id)
        .bind(&canonical)
        .bind(generation)
        .bind(now)
        .execute(&mut *db)
        .await?
        .rows_affected()
    } else {
        sqlx::query("INSERT INTO storage_manual_requests VALUES(?,?) ON CONFLICT DO NOTHING")
            .bind(&canonical)
            .bind(now)
            .execute(&mut *db)
            .await?
            .rows_affected()
    };
    if changed != 0 || liked_generation.is_none() {
        // A deliberate manual request can retry a failed job, but still
        // respects owner cancellation, pending deletions and ready copies.
        plan::enqueue_audio(db, now, None, liked_generation.is_none(), Some(&canonical)).await?;
    }
    Ok(changed != 0)
}
