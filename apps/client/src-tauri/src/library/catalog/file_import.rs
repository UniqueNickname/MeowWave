//! Resolve the selected identity without manufacturing an external audio source.
use super::{
    metadata::{credentials, verify_profile},
    *,
};
use crate::{
    audio::AudioError, auth::api::send_json_bounded, library::local_profile::ProfileScope,
};

pub(crate) struct FileRecording {
    pub(crate) id: Uuid,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) artist_artwork: Option<String>,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) disc: Option<u32>,
    pub(crate) position: Option<u32>,
    pub(crate) metadata: serde_json::Value,
    pub(crate) payload: String,
}

pub(crate) async fn resolve(
    state: &AuthClient,
    scope: &ProfileScope,
    recording_id: Option<Uuid>,
    discovery_id: Option<&str>,
) -> Result<FileRecording, AudioError> {
    let (origin, account, device, access) = credentials(state)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    if device != scope.device
        || crate::library::profile_db::profile_path(&state.data_root, &origin, account)
            != scope.path
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let request = if let Some(id) = recording_id {
        let url = endpoint(&origin, &format!("v1/catalog/recordings/{id}"))
            .map_err(|_| AudioError::ExternalSourceMissing)?;
        state.http.get(url)
    } else {
        let id = discovery_id
            .filter(|id| {
                (1..=20).contains(&id.len())
                    && !id.starts_with('0')
                    && id.bytes().all(|byte| byte.is_ascii_digit())
            })
            .ok_or(AudioError::ExternalSourceMissing)?;
        let url = endpoint(
            &origin,
            &format!("v1/catalog/discovery/recordings/{id}/import"),
        )
        .map_err(|_| AudioError::ExternalSourceMissing)?;
        state.http.post(url)
    };
    let mut recording: Recording =
        send_json_bounded(request.bearer_auth(access.as_str()), 64 * 1024)
            .await
            .map_err(|error| {
                eprintln!(
                    "meowwave: manual audio catalog resolution failed: {}",
                    crate::downloads::error_code(&error)
                );
                AudioError::ExternalProviderUnavailable
            })?;
    verify_profile(state, &origin, account, device)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    // The successful exact-ID import is evidence for this discovery identity.
    if recording_id.is_none() {
        let metadata = recording
            .metadata
            .get_or_insert_with(|| serde_json::json!({"revision": 0, "status": "incomplete"}));
        if let Some(fields) = metadata.as_object_mut() {
            if let Some(id) = discovery_id {
                fields
                    .entry("discovery_id")
                    .or_insert_with(|| serde_json::json!(id));
            }
        }
    }
    let payload =
        serde_json::to_string(&recording).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    Ok(FileRecording {
        id: recording.id,
        title: recording.title,
        artist: recording.artists.first().map(|artist| artist.name.clone()),
        artist_artwork: recording
            .artists
            .first()
            .and_then(|artist| artist.artwork.clone()),
        duration_ms: recording.duration_ms,
        disc: recording.disc,
        position: recording.position,
        metadata: recording.metadata.unwrap_or_default(),
        payload,
    })
}
