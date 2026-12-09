use super::*;
use crate::downloads::AutoDownloadPolicy;

async fn read_row(
    database: &mut SqliteConnection,
    device: Uuid,
) -> Result<AutoDownloadPolicy, AudioError> {
    sqlx::query("INSERT OR IGNORE INTO auto_download_policy (device_id) VALUES (?)")
        .bind(device.to_string())
        .execute(&mut *database)
        .await
        .map_err(storage_error)?;
    sqlx::query_as(
        "SELECT enabled,max_managed_bytes,reserve_free_bytes FROM auto_download_policy
         WHERE device_id=?",
    )
    .bind(device.to_string())
    .fetch_one(database)
    .await
    .map_err(storage_error)
}

pub(crate) async fn read(auth: &AuthClient) -> Result<AutoDownloadPolicy, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    read_row(&mut profile.database, profile.device).await
}

pub(crate) async fn write(
    auth: &AuthClient,
    policy: AutoDownloadPolicy,
) -> Result<AutoDownloadPolicy, AudioError> {
    if !(0..=1_099_511_627_776).contains(&policy.max_managed_bytes)
        || !(0..=1_099_511_627_776).contains(&policy.reserve_free_bytes)
    {
        return Err(AudioError::AudioUnavailable);
    }
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let mut tx = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    sqlx::query(
        "INSERT INTO auto_download_policy (device_id,enabled,max_managed_bytes,reserve_free_bytes)
         VALUES (?,?,?,?) ON CONFLICT(device_id) DO UPDATE SET enabled=excluded.enabled,
         max_managed_bytes=excluded.max_managed_bytes,reserve_free_bytes=excluded.reserve_free_bytes",
    )
    .bind(profile.device.to_string())
    .bind(policy.enabled)
    .bind(policy.max_managed_bytes)
    .bind(policy.reserve_free_bytes)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "UPDATE auto_download_intents SET next_attempt_at=0 WHERE device_id=? AND suppressed=0",
    )
    .bind(profile.device.to_string())
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(policy)
}
