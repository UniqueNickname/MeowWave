use super::*;

#[tauri::command]
pub(crate) async fn request_storage_downloads(
    auth: State<'_, AuthClient>,
    recording_ids: Vec<Uuid>,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        if recording_ids.is_empty() || recording_ids.len() > 500 {
            return Err(AudioError::AudioUnavailable);
        }
        let mut ids = recording_ids;
        ids.sort_unstable();
        ids.dedup();
        let mut profile = local_audio::LocalAudioProfile::open(&auth, None).await?;
        profile.request_storage_audio(&ids).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, recording_ids);
        Err(AudioError::AudioUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn queue_discovery_download(
    auth: State<'_, AuthClient>,
    discovery_id: String,
    youtube_id: Option<String>,
    ignore_duration: Option<bool>,
) -> Result<String, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::storage_discovery::enqueue(
            &auth,
            &discovery_id,
            youtube_id.as_deref(),
            ignore_duration.unwrap_or(false),
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, discovery_id, youtube_id, ignore_duration);
        Err(AudioError::AudioUnavailable)
    }
}
