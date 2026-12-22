//! Repair previously verified manual VK assets individually, without library rescans.
use std::{
    collections::HashSet,
    sync::{Mutex, OnceLock},
};

use meowwave_native_music::{audio_provenance::Delivery, provider_registry::ProviderId};
use sqlx::Connection;

use super::*;

mod probe;
use probe::incomplete;
pub(super) use probe::measure;

fn repairable(asset: &ManagedAudio) -> bool {
    asset.audio_quality.is_none()
        && asset
            .provenance
            .as_deref()
            .and_then(|value| serde_json::from_str::<AudioProvenance>(value).ok())
            .is_some_and(|value| {
                value.downloaded_via == Delivery::Manual
                    && value
                        .origin
                        .is_some_and(|origin| origin.provider == ProviderId::VkMusic)
            })
}

static ATTEMPTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Existing VK files are repaired only when individually opened and verified,
/// never by rescanning the saved library or on every list render.
pub(super) async fn repair(
    profile: &mut LocalAudioProfile<'_>,
    asset: &mut ManagedAudio,
    path: &Path,
) {
    if !repairable(asset) {
        return;
    }
    {
        let Ok(mut attempted) = ATTEMPTED.get_or_init(Default::default).lock() else {
            return;
        };
        if attempted.len() >= 512 || !attempted.insert(asset.asset_id.clone()) {
            return;
        }
    }
    let path = path.to_owned();
    let expected = (asset.size_bytes, asset.sha256.clone());
    let Ok(Some(audio)) = tauri::async_runtime::spawn_blocking(move || {
        let audio = measure(&path)?;
        if incomplete(&audio) || digest(&path).ok()? != expected {
            return None;
        }
        Some(audio)
    })
    .await
    else {
        return;
    };
    let Ok(encoded) = serde_json::to_string(&audio) else {
        return;
    };
    let Ok(mut tx) = profile.database.begin().await else {
        return;
    };
    let result = sqlx::query(
        "UPDATE managed_audio SET audio_quality=? WHERE recording_id=? AND asset_id=? AND sha256=? AND audio_quality IS NULL",
    )
    .bind(&encoded)
    .bind(&asset.recording_id)
    .bind(&asset.asset_id)
    .bind(&asset.sha256)
    .execute(&mut *tx)
    .await;
    if !result.is_ok_and(|result| result.rows_affected() == 1) {
        return;
    }
    if sqlx::query(
        "UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1",
    )
    .execute(&mut *tx)
    .await
    .is_ok()
        && tx.commit().await.is_ok()
    {
        asset.audio_quality = Some(encoded);
    }
}
