use super::*;
use crate::downloads::{file_details::FileDetails, models::DownloadInventorySnapshot};
use crate::library::local_audio::managed::{
    inventory::{self, Inventory},
    DownloadDisplay, ManagedAudio,
};

pub(crate) async fn snapshot(
    auth: &AuthClient,
    known_revision: Option<&str>,
    reconcile: bool,
    preview: bool,
    recording_ids: Option<&[Uuid]>,
) -> Result<DownloadInventorySnapshot, AudioError> {
    let Inventory {
        revision,
        registry,
        unavailable_ids,
        preview_total,
    } = match recording_ids {
        Some(ids) => inventory::read_priority(auth, ids).await?,
        None => inventory::read(auth, known_revision, reconcile, preview).await?,
    };
    Ok(DownloadInventorySnapshot {
        revision,
        items: registry.map(|rows| {
            rows.into_iter()
                .map(|(asset, display)| item(asset, display))
                .collect()
        }),
        unavailable_ids,
        preview_total,
    })
}

pub(crate) async fn list(auth: &AuthClient) -> Result<Vec<DownloadItem>, AudioError> {
    // Compatibility API. Do not advertise a missing file to older consumers.
    let first = snapshot(auth, None, false, false, None).await?;
    let check = snapshot(auth, None, true, false, None).await?;
    if first.revision != check.revision {
        return Err(AudioError::AudioLinkStorageUnavailable);
    }
    let missing: std::collections::HashSet<_> = check
        .unavailable_ids
        .unwrap_or_default()
        .into_iter()
        .collect();
    Ok(first
        .items
        .unwrap_or_default()
        .into_iter()
        .filter(|item| !missing.contains(&item.recording_id))
        .collect())
}

pub(crate) async fn revision(auth: &AuthClient) -> Result<String, AudioError> {
    // Matching a value that cannot exist is not a fast read; obtain the stamp
    // directly for the older revision IPC.
    let scope = scope(auth).await?;
    let mut db = crate::library::profile_db::open_database(&scope.path)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let _lease = crate::library::local_profile::hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    inventory::revision(&mut db).await
}

fn item(asset: ManagedAudio, display: DownloadDisplay) -> DownloadItem {
    DownloadItem {
        file_details: FileDetails::with_legacy_provider(
            asset.provenance.as_deref(),
            asset.legacy_source_provider,
            asset.audio_quality.as_deref(),
        )
        .map(|metadata| metadata.with_declared_origin(asset.declared_import_origin)),
        recording_id: asset.recording_id,
        asset_id: asset.asset_id,
        content_id: Uuid::new_v5(&Uuid::NAMESPACE_OID, &asset.sha256),
        title: display.title.unwrap_or(asset.title),
        size_bytes: asset.size_bytes,
        duration_ms: asset.duration_ms,
        saved_at: asset.saved_at,
        artist: display.artist,
        version_kind: display.version_kind,
        album: display.album,
        artwork_key: display.artwork_key,
        artist_artwork_url: display.artist_artwork_url,
        recovery_query: display.recovery_query,
        identity_keys: display.identity_keys,
        discovery_track_id: display.discovery_track_id,
        discovery_artist_id: display.discovery_artist_id,
        discovery_album_id: display.discovery_album_id,
    }
}
