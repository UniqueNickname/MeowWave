//! Explicit deletion of an app-managed local copy, never a manually linked file.
use super::*;

pub(crate) async fn remove_managed(
    auth: &AuthClient,
    recording: Uuid,
    loaded_path: Option<&[u16]>,
) -> Result<(), AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let directory = profile.managed_directory()?;
    let (asset, path) = profile
        .verified_managed(recording)
        .await?
        .ok_or(AudioError::FileMissing)?;
    let id = Uuid::parse_str(&asset.asset_id)
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    if loaded_path
        .map(windows_path)
        .is_some_and(|other| canonical_key(&other).is_none() || matches_path(&path, &other))
    {
        return Err(AudioError::DownloadInUse);
    }
    let linked = profile
        .linked(recording)
        .await?
        .map(|wide| windows_path(&wide))
        .is_some_and(|path| regular_file(&path));
    let mut transaction = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    if manual_paths(&mut transaction)
        .await?
        .iter()
        .any(|other| matches_path(&path, other))
    {
        return Err(AudioError::DownloadDeleteProtected);
    }
    let retired =
        quarantine::retire(&directory, &path, id).ok_or(AudioError::AudioLinkStorageUnavailable)?;
    let result = async {
        let deleted = sqlx::query(
            "DELETE FROM managed_audio WHERE recording_id=? AND asset_id=?",
        )
        .bind(recording.to_string())
        .bind(&asset.asset_id)
        .execute(&mut *transaction)
        .await
        .map_err(storage_error)?;
        if deleted.rows_affected() != 1 {
            return Err(AudioError::AudioLinkStorageUnavailable);
        }
        // Keep the user's explicit decision on this device until they unlike
        // and like again. A future explicit download is still permitted.
        sqlx::query(
            "INSERT INTO auto_download_intents (device_id,recording_id,suppressed)
             VALUES (?,?,1) ON CONFLICT(device_id,recording_id) DO UPDATE SET suppressed=1",
        )
        .bind(profile.device.to_string())
        .bind(recording.to_string())
        .execute(&mut *transaction)
        .await
        .map_err(storage_error)?;
        sqlx::query(
            "UPDATE provider_observations SET download_requested=0,download_error=NULL
             WHERE device_id=? AND recording_id=?",
        )
        .bind(profile.device.to_string())
        .bind(recording.to_string())
        .execute(&mut *transaction)
        .await
        .map_err(storage_error)?;
        let state = if linked {
            FileState::Available
        } else {
            FileState::Removed
        };
        enqueue(&mut transaction, profile.device, recording, state)
            .await
            .map_err(storage_error)?;
        transaction.commit().await.map_err(storage_error)
    }
    .await;
    if result.is_err() {
        quarantine::restore_if_needed(&directory, &path, id);
        return result;
    }
    // A failed unlink is recovered by the existing quarantine sweeper.
    let _ = fs::remove_file(retired);
    Ok(())
}
