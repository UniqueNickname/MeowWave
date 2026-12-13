use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{AuthClient, LocalAudioProfile};
use crate::audio::AudioError;

pub(super) const MAX_PARALLELISM: u8 = 5;

pub(super) async fn read(db: &mut SqliteConnection, device: Uuid) -> Result<u8, sqlx::Error> {
    let value: Option<i64> =
        sqlx::query_scalar("SELECT parallelism FROM embedding_analysis_settings WHERE device_id=?")
            .bind(device.to_string())
            .fetch_optional(db)
            .await?;
    Ok(value.unwrap_or(1).clamp(1, i64::from(MAX_PARALLELISM)) as u8)
}

pub(crate) async fn write(auth: &AuthClient, parallelism: u8) -> Result<(), AudioError> {
    if !(1..=MAX_PARALLELISM).contains(&parallelism) {
        return Err(AudioError::AudioUnavailable);
    }
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    sqlx::query(
        "INSERT INTO embedding_analysis_settings (device_id,parallelism) VALUES (?,?)
         ON CONFLICT(device_id) DO UPDATE SET parallelism=excluded.parallelism",
    )
    .bind(profile.device.to_string())
    .bind(i64::from(parallelism))
    .execute(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    Ok(())
}
