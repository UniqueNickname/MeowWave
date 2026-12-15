//! A native selection is accepted independently of the active transfer.
pub(crate) mod review;

pub(crate) fn valid_vk_audio_id(value: &str) -> bool {
    let Some((owner, track)) = value.split_once('_') else {
        return false;
    };
    owner
        .parse::<i64>()
        .is_ok_and(|id| id != 0 && id.to_string() == owner)
        && track
            .parse::<i64>()
            .is_ok_and(|id| id > 0 && id.to_string() == track)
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
) -> Result<Option<String>, AudioError> {
    #[cfg(windows)]
    {
        if let Some(id) = vk_audio_id {
            super::windows::local_file::enqueue_vk(&auth, request, &id)
                .await
                .map(Some)
        } else {
            super::windows::local_file::enqueue(&app, &auth, request).await
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (app, auth, request, vk_audio_id);
        Err(AudioError::AudioUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_vk_audio_id;

    #[test]
    fn vk_ids_are_canonical_and_single_track_only() {
        for id in ["-123_456", "123_456"] {
            assert!(valid_vk_audio_id(id));
        }
        for id in [
            "0_456",
            "-0_456",
            "1_0",
            "01_456",
            "1_02",
            "1_-2",
            "1_2_3",
            "1_2&access_token=x",
            "https://vk.com/audio1_2",
            "9223372036854775808_1",
        ] {
            assert!(!valid_vk_audio_id(id));
        }
    }
}
