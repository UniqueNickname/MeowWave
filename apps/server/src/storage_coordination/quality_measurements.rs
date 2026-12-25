//! Evidence from the audio stream measured by the owning Storage. Legacy
//! aggregate container bitrates are not promoted to stream measurements.
use sqlx::{Sqlite, Transaction};

use crate::auth::AuthFailure;

pub(super) async fn record(
    tx: &mut Transaction<'_, Sqlite>,
    asset: &str,
    bitrate: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO storage_audio_stream_measurements (asset_id, bitrate)
         VALUES (?, ?) ON CONFLICT(asset_id) DO UPDATE SET bitrate=excluded.bitrate",
    )
    .bind(asset)
    .bind(bitrate)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
