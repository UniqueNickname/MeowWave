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
    priority: i64,
) -> Result<bool, AuthFailure> {
    let canonical = canonical_recording(db, recording).await?;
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
        plan::enqueue_audio(
            db,
            now,
            None,
            liked_generation.is_none(),
            Some(&canonical),
            priority,
        )
        .await?;
    }
    Ok(changed != 0)
}

async fn canonical_recording(
    db: &mut SqliteConnection,
    recording: &str,
) -> Result<String, AuthFailure> {
    sqlx::query_scalar(
        "WITH RECURSIVE target(id) AS (
             SELECT ?1 UNION SELECT r.merged_to FROM recordings r JOIN target t ON r.id=t.id
             WHERE r.merged_to IS NOT NULL
         )
         SELECT r.id FROM recordings r JOIN target t ON r.id=t.id WHERE r.merged_to IS NULL",
    )
    .bind(recording)
    .fetch_optional(&mut *db)
    .await?
    .ok_or(AuthFailure::TrackNotFound)
}

/// Authorize copying only the bytes explicitly offered by the importing device.
/// Fence an older external acquisition immediately; an existing ready asset is
/// not overwritten. The normal direct-upload path still verifies all bytes.
pub(crate) async fn request_local_import(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    digest: &str,
) -> Result<bool, AuthFailure> {
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(AuthFailure::Validation);
    }
    let canonical = canonical_recording(db, recording).await?;
    let changed = sqlx::query(
        "INSERT INTO storage_local_import_uploads VALUES(?,?,?,?)
         ON CONFLICT(user_id,device_id,recording_id) DO UPDATE SET digest=excluded.digest
         WHERE digest<>excluded.digest",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&canonical)
    .bind(digest)
    .execute(&mut *db)
    .await?
    .rows_affected()
        != 0;
    if changed {
        sqlx::query(
            "UPDATE storage_jobs SET status='queued',attempt=0,fence=fence+1,
                 node_id=NULL,lease_generation=NULL,lease_until=NULL,next_attempt_at=0,error_code=NULL
             WHERE recording_id=? AND kind IN ('resolve','audio') AND quality_profile='original' AND status IN ('queued','retry','running')
               AND NOT EXISTS (SELECT 1 FROM storage_client_upload_leases l
                               WHERE l.job_id=storage_jobs.id AND l.fence=storage_jobs.fence
                                 AND EXISTS (SELECT 1 FROM storage_local_import_targets t
                                             WHERE t.recording_id=storage_jobs.recording_id AND t.digest=l.digest))",
        )
        .bind(&canonical)
        .execute(&mut *db)
        .await?;
    }
    request(db, account, &canonical, None, super::PRIORITY_IMPORT).await?;
    Ok(changed)
}

/// An explicit upgrade preserves the old ready copy while the exact newly
/// verified client bytes are delivered as a distinct content-addressed asset.
pub(crate) async fn request_quality_upgrade(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    digest: &str,
) -> Result<bool, AuthFailure> {
    let canonical = canonical_recording(db, recording).await?;
    let changed = request_local_import(db, account, &canonical, digest).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    plan::fence_unpermitted(db).await?;
    // When no ready copy exists, the normal exact-digest local import job
    // already carries this intent. A ready copy must not suppress an upgrade.
    let queued = sqlx::query(concat!(
        "INSERT INTO storage_jobs(id,recording_id,kind,quality_profile,priority,created_at)
         SELECT lower(hex(randomblob(16))),?1,'audio','upgrade:'||?2,?4,?3
         WHERE NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=?1
             AND j.status='cancelled' AND j.error_code='OWNER_CANCELLED')
         AND NOT EXISTS (SELECT 1 FROM storage_deletions d JOIN audio_assets aa ON aa.sha256=d.object_key
             WHERE aa.recording_id=?1 AND d.completed_at IS NULL)
         AND EXISTS (SELECT 1 FROM audio_assets a JOIN storage_audio_objects x ON x.asset_id=a.id
             JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
             JOIN storage_nodes n ON n.id=o.node_id WHERE a.recording_id=?1 AND ",
        include_str!("ready_audio.sql"),
        ") AND NOT EXISTS (SELECT 1 FROM audio_assets a JOIN storage_audio_objects x ON x.asset_id=a.id
             JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
             JOIN storage_nodes n ON n.id=o.node_id WHERE a.recording_id=?1 AND a.sha256=?2 AND ",
        include_str!("ready_audio.sql"),
        ") ON CONFLICT DO NOTHING"
    ))
    .bind(&canonical).bind(digest).bind(now).bind(super::PRIORITY_UPGRADE)
    .execute(db).await?.rows_affected();
    Ok(changed || queued != 0)
}

pub(crate) async fn request_quality_improvement(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: uuid::Uuid,
    recording: &str,
) -> Result<bool, AuthFailure> {
    let canonical = canonical_recording(db, recording).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    plan::fence_unpermitted(db).await?;
    super::quality_upgrade::request(db, account, op_id, &canonical, now).await
}
