//! Rebuild missing shared copies from durable collection intent.
use sqlx::{Sqlite, Transaction};

use super::login::AuthFailure;

/// Manual batches cover every intent; reconnect catch-up covers locally available
/// recordings. A temporarily offline, enabled node still owns its known copies.
pub(super) async fn enqueue_missing(
    tx: &mut Transaction<'_, Sqlite>,
    now: i64,
    batch: Option<&str>,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO storage_jobs (id, recording_id, kind, created_at, batch_id, priority)
         SELECT lower(hex(randomblob(16))), i.recording_id, 'resolve', ?1, ?2,
                CASE WHEN EXISTS (
                    SELECT 1 FROM device_availability d WHERE d.recording_id = i.recording_id
                    AND d.state = 'available'
                ) THEN 10 ELSE 0 END
         FROM storage_recording_intents i JOIN recordings r ON r.id = i.recording_id
         WHERE r.merged_to IS NULL
           AND (?2 IS NOT NULL OR EXISTS (
             SELECT 1 FROM device_availability d WHERE d.recording_id = i.recording_id
             AND d.state = 'available'
           ))
           AND NOT EXISTS (
             SELECT 1 FROM storage_jobs j WHERE j.recording_id = i.recording_id
             AND j.kind IN ('resolve', 'audio') AND j.status IN ('queued', 'running', 'retry')
           )
           AND NOT EXISTS (
             SELECT 1 FROM audio_assets a JOIN storage_audio_objects x ON x.asset_id = a.id
             JOIN storage_objects o ON o.node_id = x.node_id AND o.object_key = x.object_key
             JOIN storage_nodes n ON n.id = o.node_id
             WHERE a.recording_id = i.recording_id AND a.verification_state = 'verified'
             AND o.status = 'ready' AND n.enabled = 1 AND n.revoked_at IS NULL
           )
         ON CONFLICT DO NOTHING",
    )
    .bind(now)
    .bind(batch)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO storage_jobs (id, release_id, kind, created_at, batch_id)
         SELECT lower(hex(randomblob(16))), i.release_id, 'artwork', ?1, ?2
         FROM storage_release_intents i
         WHERE (?2 IS NOT NULL OR EXISTS (
             SELECT 1 FROM release_tracks t JOIN device_availability d
             ON d.recording_id = t.recording_id WHERE t.release_id = i.release_id
             AND d.state = 'available'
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
    .execute(&mut **tx)
    .await?;
    Ok(())
}
