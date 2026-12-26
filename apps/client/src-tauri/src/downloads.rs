//! One active, cancellable, profile-scoped Windows download.
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use crate::library::local_audio;
use crate::{
    audio::AudioError,
    auth::{AuthClient, AuthError},
    library::catalog,
    music::MusicProvider,
};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

mod file_details;
pub(crate) mod local_file;
mod models;
pub(crate) mod storage_request;
#[cfg(windows)]
pub(crate) use models::AnalysisTrack;
#[cfg(windows)]
use models::Phase;
pub(crate) use models::{AnalysisStatus, DownloadItem, DownloadStatus};
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub(crate) use windows::{inspect, inspect_with_duration, DownloadService};

#[cfg(not(windows))]
#[derive(Default)]
pub(crate) struct DownloadService;

#[tauri::command]
pub(crate) async fn download_start(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    recording_id: Uuid,
    youtube_id: Option<String>,
    ignore_duration: Option<bool>,
    upgrade: Option<bool>,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        if upgrade.unwrap_or(false) {
            if youtube_id.is_some() || ignore_duration.unwrap_or(false) {
                return Err(AudioError::DownloadIdentityMismatch);
            }
            return service.upgrade(&auth, recording_id).await;
        }
        let ignore_duration = ignore_duration.unwrap_or(false);
        service
            .start(&auth, recording_id, youtube_id.as_deref(), ignore_duration)
            .await
    }
    #[cfg(not(windows))]
    {
        let _ = (
            service,
            auth,
            recording_id,
            youtube_id,
            ignore_duration,
            upgrade,
        );
        Err(AudioError::AudioUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn download_status(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
) -> Result<Option<DownloadStatus>, AudioError> {
    #[cfg(windows)]
    {
        service.status(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = (service, auth);
        Ok(None)
    }
}

#[tauri::command]
pub(crate) async fn download_cancel(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    recording_id: Uuid,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        service.cancel(&auth, recording_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (service, auth, recording_id);
        Ok(false)
    }
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn download_remove(
    service: State<'_, DownloadService>,
    audio: State<'_, crate::audio::AudioService>,
    auth: State<'_, AuthClient>,
    recording_id: Uuid,
) -> Result<(), AudioError> {
    let _lease = service
        .maintenance_guard()
        .ok_or(AudioError::DownloadBusy)?;
    audio.remove_managed(&auth, recording_id).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn download_remove(recording_id: Uuid) -> Result<(), AudioError> {
    let _ = recording_id;
    Err(AudioError::AudioUnavailable)
}

#[tauri::command]
pub(crate) async fn download_list(
    auth: State<'_, AuthClient>,
) -> Result<Vec<DownloadItem>, AudioError> {
    #[cfg(windows)]
    {
        windows::inventory::list(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Ok(Vec::new())
    }
}

#[tauri::command]
pub(crate) async fn download_inventory_revision(
    auth: State<'_, AuthClient>,
) -> Result<String, AudioError> {
    #[cfg(windows)]
    {
        windows::inventory::revision(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Ok(String::new())
    }
}

#[tauri::command]
pub(crate) async fn download_inventory_snapshot(
    auth: State<'_, AuthClient>,
    known_revision: Option<String>,
    reconcile: Option<bool>,
    preview: Option<bool>,
    recording_ids: Option<Vec<Uuid>>,
) -> Result<models::DownloadInventorySnapshot, AudioError> {
    #[cfg(windows)]
    {
        windows::inventory::snapshot(
            &auth,
            known_revision.as_deref(),
            reconcile.unwrap_or_default(),
            preview.unwrap_or_default(),
            recording_ids.as_deref(),
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, known_revision, reconcile, preview, recording_ids);
        Err(AudioError::AudioUnavailable)
    }
}

mod queue_status;
pub(crate) use queue_status::QueuedDownload;

#[cfg(windows)]
pub(crate) fn error_code(error: &impl Serialize) -> String {
    let value = serde_json::to_value(error).unwrap_or_default();
    value
        .as_str()
        .or_else(|| value.get("code").and_then(serde_json::Value::as_str))
        .unwrap_or("UNKNOWN_ERROR")
        .to_owned()
}

#[tauri::command]
pub(crate) async fn download_queue(
    auth: State<'_, AuthClient>,
) -> Result<Vec<QueuedDownload>, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::queue(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Ok(Vec::new())
    }
}

#[tauri::command]
pub(crate) async fn download_retry(
    auth: State<'_, AuthClient>,
    operation_id: String,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        let result = local_audio::auto_download::retry(&auth, &operation_id).await;
        if matches!(result, Ok(true)) {
            auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
        }
        result
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, operation_id);
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn download_discard(
    auth: State<'_, AuthClient>,
    operation_id: String,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::discard(&auth, &operation_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, operation_id);
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn playlist_download_enabled(
    auth: State<'_, AuthClient>,
    playlist_id: Uuid,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::playlist_enabled(&auth, playlist_id).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, playlist_id);
        Ok(false)
    }
}

#[tauri::command]
pub(crate) async fn set_playlist_download_enabled(
    auth: State<'_, AuthClient>,
    playlist_id: Uuid,
    enabled: bool,
) -> Result<bool, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::set_playlist_enabled(&auth, playlist_id, enabled).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, playlist_id, enabled);
        Err(AudioError::AudioUnavailable)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExternalAction {
    Like,
    Download,
    DownloadYoutube,
    DownloadYoutubeIgnoreDuration,
}

#[tauri::command]
pub(crate) async fn request_external_action(
    state: State<'_, AuthClient>,
    provider: MusicProvider,
    external_id: String,
    title: String,
    duration_ms: Option<u64>,
    action: ExternalAction,
    metadata: Option<catalog::display_metadata::DisplayMetadata>,
) -> Result<(), AuthError> {
    #[cfg(windows)]
    {
        catalog::observations::request_external_action(
            &state,
            provider,
            external_id,
            title,
            duration_ms,
            action,
            metadata,
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (
            state,
            provider,
            external_id,
            title,
            duration_ms,
            action,
            metadata,
        );
        Err(AuthError::ServiceUnavailable)
    }
}

#[derive(Deserialize, Serialize)]
#[cfg_attr(windows, derive(sqlx::FromRow))]
pub(crate) struct AutoDownloadPolicy {
    pub(crate) enabled: bool,
    pub(crate) auto_cleanup_enabled: bool,
    pub(crate) max_managed_bytes: i64,
    pub(crate) reserve_free_bytes: i64,
}

#[derive(Serialize)]
pub(crate) struct AutoDownloadSettings {
    #[serde(flatten)]
    pub(crate) policy: AutoDownloadPolicy,
    pub(crate) used_bytes: i64,
    pub(crate) storage_directory: String,
    pub(crate) storage_directory_available: bool,
    pub(crate) storage_root: Option<String>,
    pub(crate) migration_cleanup_pending: bool,
    pub(crate) profile_directory: String,
    pub(crate) device_id: uuid::Uuid,
    pub(crate) legacy_audio_only: bool,
    pub(crate) directory_migration_pending: bool,
    pub(crate) directory_move_error: Option<String>,
    pub(crate) directory_migration_target: Option<String>,
}

#[tauri::command]
pub(crate) async fn auto_download_policy(
    auth: State<'_, AuthClient>,
) -> Result<AutoDownloadSettings, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::read(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Err(AudioError::AudioUnavailable)
    }
}

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn set_download_directory(
    service: State<'_, DownloadService>,
    auth: State<'_, AuthClient>,
    root: Option<String>,
    audio: State<'_, crate::audio::AudioService>,
    progress: tauri::ipc::Channel<local_audio::directory::DirectoryProgress>,
) -> Result<AutoDownloadSettings, AudioError> {
    let _lease = service
        .maintenance_guard()
        .ok_or(AudioError::DownloadBusy)?;
    audio
        .migrate_download_directory(&auth, root, progress)
        .await?;
    local_audio::auto_download::read(&auth).await
}

#[cfg(not(windows))]
#[tauri::command]
pub(crate) async fn set_download_directory(
    root: Option<String>,
) -> Result<AutoDownloadSettings, AudioError> {
    let _ = root;
    Err(AudioError::AudioUnavailable)
}

#[tauri::command]
pub(crate) async fn set_auto_download_policy(
    auth: State<'_, AuthClient>,
    policy: AutoDownloadPolicy,
    expected_profile_directory: Option<String>,
    expected_device_id: Option<uuid::Uuid>,
) -> Result<AutoDownloadPolicy, AudioError> {
    #[cfg(windows)]
    {
        local_audio::auto_download::write(
            &auth,
            policy,
            expected_profile_directory.as_deref(),
            expected_device_id,
        )
        .await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, policy, expected_profile_directory, expected_device_id);
        Err(AudioError::AudioUnavailable)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExternalPlaylistInput {
    pub(crate) provider: MusicProvider,
    pub(crate) external_id: String,
    pub(crate) title: String,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) playlist_id: Uuid,
    pub(crate) operation_id: Uuid,
}

#[tauri::command]
pub(crate) async fn request_external_playlist(
    auth: State<'_, AuthClient>,
    input: ExternalPlaylistInput,
) -> Result<(), AuthError> {
    #[cfg(windows)]
    {
        catalog::observations::request(&auth, input).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, input);
        Err(AuthError::ServiceUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn embedding_analysis_status(
    auth: State<'_, AuthClient>,
) -> Result<AnalysisStatus, AudioError> {
    #[cfg(windows)]
    {
        local_audio::analysis::activity::read(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Ok(AnalysisStatus {
            phase: "unsupported",
            recording_id: None,
            total: 0,
            complete: 0,
            retry: 0,
            model_known: false,
            parallelism: 1,
            active_count: 0,
            analyzing_count: 0,
            server_limit: None,
            timing_samples: 0,
            average_analysis_ms: None,
            estimated_remaining_ms: None,
            tracks: Vec::new(),
        })
    }
}

#[tauri::command]
pub(crate) async fn set_embedding_parallelism(
    auth: State<'_, AuthClient>,
    parallelism: u8,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        local_audio::analysis::settings::write(&auth, parallelism).await?;
        auth.wake.notice(crate::profile_work::wake::Lane::Analysis);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, parallelism);
        Err(AudioError::AudioUnavailable)
    }
}

pub(crate) mod profile_location;
