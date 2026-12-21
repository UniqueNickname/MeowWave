#![cfg(any(windows, test))]

//! An optional source observation must not permanently block a downloaded
//! file's plain availability. Bare reports never publish a source or artwork.
use std::future::Future;

use sqlx::SqliteConnection;

use super::{cache, AuthError, PendingEdit, Report, Uuid};
use crate::library::availability::FileState;

fn annotated_available(payload: &str) -> bool {
    serde_json::from_str::<Report>(payload)
        .is_ok_and(|report| report.state == FileState::Available && report.download.is_some())
}

pub(super) async fn recover_legacy<F>(
    db: &mut SqliteConnection,
    device: Uuid,
    mut verify: impl FnMut(Uuid) -> F,
) -> Result<(), AuthError>
where
    F: Future<Output = Option<String>>,
{
    // Older clients did not keep the server's rejection code. Recover only a
    // latest annotated report backed by a verified asset on this device. A
    // prior conflict or newer file-state report must be handled as-is.
    let stale = sqlx::query_as::<_, PendingEdit>(
        "SELECT p.local_seq, p.op_id, p.entity_id, p.kind, p.payload, p.base_version
         FROM managed_audio a JOIN outbox p ON p.entity_id = ?1 || '/' || a.recording_id
         WHERE p.kind = 'availability' AND p.state = 'conflict'
           AND p.conflict_revision IS NULL AND json_extract(p.payload, '$.state') = 'available'
           AND json_type(p.payload, '$.download') = 'object'
           AND NOT EXISTS (
             SELECT 1 FROM outbox n WHERE n.kind = 'availability'
               AND n.entity_id = p.entity_id AND n.local_seq <> p.local_seq
               AND (n.local_seq > p.local_seq OR n.state <> 'acknowledged')
           )
         ORDER BY p.local_seq LIMIT 20",
    )
    .bind(device.to_string())
    .fetch_all(&mut *db)
    .await
    .map_err(cache::storage_error)?;
    for op in stale {
        if !annotated_available(&op.payload) {
            continue;
        }
        let recording = op.scoped_entity_id()?;
        let Some(asset) = verify(recording).await else {
            continue;
        };
        // Run hashing outside the writer lock; repeat conditions in the
        // atomic write so removing/replacing a file cannot race this repair.
        sqlx::query(
            "UPDATE outbox AS p SET op_id = ?, state = 'pending', payload = '{\"state\":\"available\"}'
             WHERE p.kind = 'availability' AND p.local_seq = ? AND p.op_id = ?
               AND p.state = 'conflict' AND p.conflict_revision IS NULL
               AND EXISTS (SELECT 1 FROM managed_audio a WHERE a.recording_id = ? AND a.asset_id = ?)
               AND NOT EXISTS (
                 SELECT 1 FROM outbox n WHERE n.kind = 'availability'
                   AND n.entity_id = p.entity_id AND n.local_seq <> p.local_seq
                   AND (n.local_seq > p.local_seq OR n.state <> 'acknowledged')
               )",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(op.local_seq)
        .bind(op.op_id)
        .bind(recording.to_string())
        .bind(asset)
        .execute(&mut *db)
        .await
        .map_err(cache::storage_error)?;
    }
    Ok(())
}
