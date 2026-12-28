//! Cancel this device's durable intents without touching verified files or shared jobs.
use super::*;

pub(crate) async fn cancel_all(profile: &mut LocalAudioProfile<'_>) -> Result<(), AudioError> {
    cancel_rows(&mut profile.database, profile.device).await
}

async fn cancel_rows(db: &mut SqliteConnection, device: Uuid) -> Result<(), AudioError> {
    let device = device.to_string();
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    // Include automatic reasons hidden by a manual row, otherwise discarding
    // that row would immediately expose the same liked/playlist job again.
    sqlx::query(
        "INSERT INTO auto_download_intents(device_id,recording_id,suppressed)
         SELECT ?1,r.recording_id,1 FROM (
           SELECT recording_id FROM auto_download_likes
             WHERE coalesce((SELECT enabled FROM auto_download_policy WHERE device_id=?1),1)=1
           UNION SELECT recording_id FROM playlist_download_tracks WHERE device_id=?1
         ) r WHERE NOT EXISTS(SELECT 1 FROM managed_audio m WHERE m.recording_id=r.recording_id)
         ON CONFLICT(device_id,recording_id) DO UPDATE SET suppressed=1,download_error=NULL",
    )
    .bind(&device)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query("UPDATE provider_observations SET download_requested=0,download_error=NULL WHERE device_id=? AND download_requested=1")
        .bind(&device).execute(&mut *tx).await.map_err(storage_error)?;
    sqlx::query("DELETE FROM storage_discovery_downloads WHERE device_id=?")
        .bind(&device)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    // Caller holds the download maintenance lease, so no selected file is
    // being copied. Delete only the intent, never the user's source file.
    sqlx::query("DELETE FROM local_file_queue WHERE device_id=?")
        .bind(&device)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)
}

#[cfg(test)]
mod tests;
