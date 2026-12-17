//! A native selection is accepted independently of the active transfer.
pub(crate) mod review;

pub(crate) fn vk_audio_identity(value: &str) -> Option<(i64, i64)> {
    let mut parts = value.split('_');
    let owner_text = parts.next()?;
    let track_text = parts.next()?;
    let owner = owner_text.parse::<i64>().ok()?;
    let track = track_text.parse::<i64>().ok()?;
    if owner == 0
        || track <= 0
        || owner.to_string() != owner_text
        || track.to_string() != track_text
    {
        return None;
    }
    if let Some(key) = parts.next() {
        if key.is_empty()
            || key.len() > 128
            || !key
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    Some((owner, track))
}

pub(crate) fn valid_vk_audio_id(value: &str) -> bool {
    vk_audio_identity(value).is_some()
}

use serde::Deserialize;
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::{audio::AudioError, auth::AuthClient};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileImportRequest {
    pub(crate) recording_id: Option<Uuid>,
    pub(crate) discovery_id: Option<String>,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) duration_ms: Option<i64>,
}

#[tauri::command]
pub(crate) async fn download_import_file(
    app: AppHandle,
    auth: State<'_, AuthClient>,
    request: FileImportRequest,
    vk_audio_id: Option<String>,
    spotify_url: Option<String>,
    allow_spotify_save: Option<bool>,
) -> Result<Option<String>, AudioError> {
    #[cfg(windows)]
    {
        let result = if let Some(url) = spotify_url {
            if vk_audio_id.is_some() || allow_spotify_save != Some(true) {
                return Err(AudioError::ExternalSourceMissing);
            }
            let scope = crate::library::local_profile::profile_scope(&auth)
                .await
                .map_err(|_| AudioError::AudioProfileUnavailable)?;
            super::windows::spotidownloader::enqueue(&app, &auth, &scope, request, &url).await
        } else if let Some(id) = vk_audio_id {
            super::windows::local_file::enqueue_vk(&auth, request, &id)
                .await
                .map(Some)
        } else {
            super::windows::local_file::enqueue(&app, &auth, request).await
        };
        if matches!(result, Ok(Some(_))) {
            auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
        }
        result
    }
    #[cfg(not(windows))]
    {
        let _ = (
            app,
            auth,
            request,
            vk_audio_id,
            spotify_url,
            allow_spotify_save,
        );
        Err(AudioError::AudioUnavailable)
    }
}

/// Metadata lookup only, or an explicitly requested search on Spotify.
#[tauri::command]
pub(crate) async fn download_spotify_reference(
    auth: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    query: Option<String>,
) -> Result<Option<String>, AudioError> {
    #[cfg(windows)]
    {
        let scope = crate::library::local_profile::profile_scope(&auth)
            .await
            .map_err(|_| AudioError::AudioProfileUnavailable)?;
        let allowed = crate::music::provider_policy::load(&scope)
            .await
            .download
            .spotidownloader()
            .is_some_and(|choice| choice.enabled);
        if !allowed {
            return Ok(None);
        }
        if let Some(query) = query {
            let query = query.trim();
            if query.is_empty()
                || query.chars().count() > 300
                || query.chars().any(char::is_control)
            {
                return Err(AudioError::ExternalSourceMissing);
            }
            let mut url = tauri::Url::parse("https://open.spotify.com/")
                .map_err(|_| AudioError::ExternalSourceMissing)?;
            url.path_segments_mut()
                .map_err(|_| AudioError::ExternalSourceMissing)?
                .push("search")
                .push(query);
            tauri::async_runtime::spawn_blocking(move || review::open_review_url(url.as_str()))
                .await
                .map_err(|_| AudioError::ExternalAudioUnavailable)??;
            return Ok(None);
        }
        let Some(recording_id) = recording_id else {
            return Ok(None);
        };
        let path = format!("v1/catalog/recordings/{recording_id}");
        let mut current = auth.lock_session().await;
        let session = current
            .as_mut()
            .ok_or(AudioError::AudioProfileUnavailable)?;
        if crate::library::profile_db::profile_path(
            &auth.data_root,
            &session.origin,
            session.user.id,
        ) != scope.path
            || session.device != scope.device
        {
            return Err(AudioError::AudioProfileUnavailable);
        }
        #[derive(Deserialize)]
        struct Reference {
            spotify_url: Option<String>,
        }
        let result: Reference = session
            .request_json(&auth, &path, 64 * 1024, |url| auth.http.get(url))
            .await
            .map_err(|_| AudioError::DownloadCatalogUnavailable)?;
        Ok(result
            .spotify_url
            .and_then(|url| super::windows::spotidownloader::canonical_track(&url)))
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, recording_id, query);
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::{valid_vk_audio_id, vk_audio_identity};

    #[test]
    fn vk_ids_are_canonical_and_single_track_only() {
        for id in ["-123_456", "123_456", "-123_456_ab0123456789cd3456"] {
            assert!(valid_vk_audio_id(id));
        }
        assert_eq!(
            vk_audio_identity("-123_456_ab0123456789cd3456"),
            Some((-123, 456))
        );
        assert!(!valid_vk_audio_id(&format!("1_2_{}", "a".repeat(129))));
        for id in [
            "0_456",
            "-0_456",
            "1_0",
            "01_456",
            "1_02",
            "1_-2",
            "1_2_",
            "1_2_key_extra",
            "1_2_key,3_4",
            "1_2_key&access_token=x",
            "1_2&access_token=x",
            "https://vk.com/audio1_2",
            "9223372036854775808_1",
        ] {
            assert!(!valid_vk_audio_id(id));
        }
    }
}
