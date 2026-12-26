//! Rebuild missing shared copies from durable collection intent.
use sqlx::{Sqlite, SqliteConnection, Transaction};

use crate::auth::AuthFailure;

/// A verified copy may appear after planning, for example through a library import.
/// Reconcile unleased work before a worker can spend an attempt on it.
pub(super) async fn finish_available_audio(
    tx: &mut Transaction<'_, Sqlite>,
) -> Result<(), AuthFailure> {
    sqlx::query(concat!(
        "UPDATE storage_jobs AS j SET status='completed', error_code=NULL, waiting_for_source=0, next_attempt_at=0
         WHERE j.kind IN ('resolve','audio') AND (j.status IN ('queued','retry')
           OR (j.status='failed' AND NOT EXISTS (SELECT 1 FROM storage_jobs newer
             WHERE newer.recording_id=j.recording_id AND newer.kind IN ('resolve','audio')
               AND newer.quality_profile=j.quality_profile AND (newer.created_at,newer.id)>(j.created_at,j.id))))
           AND EXISTS (
               SELECT 1 FROM audio_assets a
               JOIN storage_audio_objects x ON x.asset_id=a.id
               JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
               JOIN storage_nodes n ON n.id=o.node_id
               WHERE a.recording_id=j.recording_id
               AND (j.quality_profile IN ('original','playback') OR j.quality_profile='upgrade:'||a.sha256) AND ",
        include_str!("ready_audio.sql"),
        ")"
    ))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn fence_unpermitted(db: &mut SqliteConnection) -> Result<(), AuthFailure> {
    sqlx::query(
        "UPDATE storage_jobs AS j SET status='cancelled', error_code='DOWNLOAD_INTENT_INACTIVE',waiting_for_source=0,
         node_id=NULL, lease_generation=NULL, lease_until=NULL, next_attempt_at=0
         WHERE j.kind IN ('resolve','audio') AND j.quality_profile<>'playback' AND j.status IN ('queued','retry','running','failed')
         AND (NOT EXISTS (SELECT 1 FROM storage_authorized_audio a WHERE a.recording_id=j.recording_id)
           OR (j.quality_profile LIKE 'upgrade:%' AND NOT EXISTS (
               SELECT 1 FROM storage_local_import_targets t WHERE t.recording_id=j.recording_id
                 AND j.quality_profile='upgrade:'||t.digest)))",
    )
    .execute(&mut *db)
    .await?;
    super::online_cache::fence_expired(db, crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?)
        .await?;
    super::quality_upgrade::fence_missing(db).await?;
    Ok(())
}

/// Automatic and manual planning cover durable download permissions.
/// A temporarily offline, enabled node still owns its known copies.
pub(super) async fn enqueue_missing(
    tx: &mut Transaction<'_, Sqlite>,
    now: i64,
    batch: Option<&str>,
    retry_terminal: bool,
    priority: i64,
) -> Result<(), AuthFailure> {
    fence_unpermitted(tx).await?;
    finish_available_audio(tx).await?;
    enqueue_audio(tx, now, batch, retry_terminal, None, priority, None).await?;
    // A permanent local download also requests its preferred album cover,
    // even if the user did not separately like the whole album. Use the same
    // canonical release ordering as Storage placement, not every edition.
    sqlx::query(
        "WITH RECURSIVE available(id) AS (
           SELECT d.recording_id FROM device_availability d
           JOIN devices dev ON dev.id=d.device_id AND dev.revoked_at IS NULL
           JOIN users u ON u.id=d.user_id AND u.status='active'
           WHERE d.state='available'
           UNION SELECT r.merged_to FROM recordings r JOIN available a ON r.id=a.id
           WHERE r.merged_to IS NOT NULL
         ), chosen(release_id) AS (
           SELECT (SELECT rel.id FROM release_tracks t
             JOIN releases rel ON rel.id=t.release_id JOIN release_groups g ON g.id=rel.group_id
             WHERE t.recording_id=a.id
             ORDER BY CASE g.type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
               rel.release_date IS NULL,rel.release_date,rel.id,t.disc,t.position LIMIT 1)
           FROM available a JOIN storage_authorized_audio i ON i.recording_id=a.id
           JOIN recordings r ON r.id=a.id AND r.merged_to IS NULL
           WHERE NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id=a.id
             AND j.status='cancelled' AND j.error_code='OWNER_CANCELLED')
         )
         INSERT INTO storage_release_intents SELECT DISTINCT release_id,?1 FROM chosen
         WHERE release_id IS NOT NULL ON CONFLICT(release_id) DO NOTHING",
    )
    .bind(now)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO storage_jobs (id, release_id, kind, created_at, batch_id)
         SELECT lower(hex(randomblob(16))), i.release_id, 'artwork', ?1, ?2
         FROM storage_release_intents i
         WHERE NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.release_id = i.release_id
             AND j.status = 'cancelled' AND j.error_code = 'OWNER_CANCELLED')
         AND (?3 OR coalesce((
             SELECT j.status FROM storage_jobs j WHERE j.release_id = i.release_id
             AND j.kind = 'artwork' ORDER BY j.created_at DESC, j.id DESC LIMIT 1
         ), '') NOT IN ('failed', 'cancelled'))
         AND (?2 IS NOT NULL OR NOT EXISTS (
             SELECT 1 FROM storage_deletions d JOIN artwork_assets a ON a.sha256 = d.object_key
             WHERE a.release_id = i.release_id AND (d.completed_at IS NULL
               OR d.requested_at >= coalesce((
                 SELECT max(j.created_at) FROM storage_jobs j WHERE j.release_id = i.release_id
                 AND j.kind = 'artwork'
               ), 0))
         ))
         AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.release_id = i.release_id
             AND j.kind = 'artwork' AND j.status IN ('queued', 'running', 'retry')
         )
         AND NOT EXISTS (
             SELECT 1 FROM artwork_assets a JOIN storage_artwork_objects x ON x.asset_id = a.id
             JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE a.release_id = i.release_id AND o.status = 'ready'
             AND n.enabled = 1 AND n.revoked_at IS NULL
         )
         ON CONFLICT DO NOTHING",
    )
    .bind(now)
    .bind(batch)
    .bind(retry_terminal)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(super) async fn enqueue_audio(
    db: &mut SqliteConnection,
    now: i64,
    batch: Option<&str>,
    retry_terminal: bool,
    recording: Option<&str>,
    priority: i64,
    source_preferences: Option<&str>,
) -> Result<(), AuthFailure> {
    sqlx::query(concat!(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at, batch_id, priority, source_preferences, waiting_for_source, error_code, status)
         SELECT lower(hex(randomblob(16))), i.recording_id, 'resolve',
           max(?1, coalesce((SELECT max(j.created_at)+1 FROM storage_jobs j WHERE j.recording_id=i.recording_id
             AND j.error_code='SOURCE_PREFERENCE_SUPERSEDED'),?1)), ?2, ?5, ?6, coalesce(json_array_length(?6)=0,0),
           CASE WHEN json_array_length(?6)=0 THEN 'WAITING_FOR_SOURCE' END,
           CASE WHEN json_array_length(?6)=0 THEN 'retry' ELSE 'queued' END
         FROM storage_authorized_audio i JOIN recordings r ON r.id = i.recording_id
         WHERE r.merged_to IS NULL AND (?4 IS NULL OR i.recording_id=?4)
           AND NOT EXISTS (SELECT 1 FROM storage_jobs j WHERE j.recording_id = i.recording_id
             AND j.status = 'cancelled' AND j.error_code = 'OWNER_CANCELLED')
           AND (?3 OR coalesce((
             SELECT CASE WHEN j.error_code IN ('DOWNLOAD_INTENT_INACTIVE','UNCONFIRMED_DOWNLOAD_INTENT') THEN '' ELSE j.status END FROM storage_jobs j WHERE j.recording_id = i.recording_id
             AND j.kind IN ('resolve', 'audio') AND j.quality_profile='original'
             ORDER BY j.created_at DESC, j.id DESC LIMIT 1
           ), '') NOT IN ('failed', 'cancelled'))
           AND (?2 IS NOT NULL OR NOT EXISTS (
             SELECT 1 FROM storage_deletions d JOIN audio_assets a ON a.sha256 = d.object_key
             WHERE a.recording_id = i.recording_id AND (d.completed_at IS NULL
               OR d.requested_at >= coalesce((
                 SELECT max(j.created_at) FROM storage_jobs j WHERE j.recording_id = i.recording_id
                 AND j.kind IN ('resolve', 'audio')
               ), 0))
           ))
           AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.recording_id = i.recording_id
             AND j.kind IN ('resolve', 'audio') AND j.status IN ('queued', 'running', 'retry') AND j.quality_profile<>'playback'
           )
           AND NOT EXISTS (
             SELECT 1 FROM audio_assets a JOIN storage_audio_objects x ON x.asset_id = a.id
             JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE a.recording_id = i.recording_id AND ",
        include_str!("ready_audio.sql"),
        "
           )
         ON CONFLICT DO NOTHING"
    ))
    .bind(now)
    .bind(batch)
    .bind(retry_terminal)
    .bind(recording)
    .bind(priority)
    .bind(source_preferences)
    .execute(db)
    .await?;
    Ok(())
}
