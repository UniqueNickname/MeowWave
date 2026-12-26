//! Copy-time progress and explicit cutover for a verified profile relocation.
use super::{AudioError, AuthClient, AutoDownloadSettings};
#[cfg(windows)]
use tauri::Manager;
use tauri::State;

#[cfg(windows)]
#[tauri::command]
pub(crate) async fn set_download_directory(
    service: State<'_, super::DownloadService>,
    auth: State<'_, AuthClient>,
    root: Option<String>,
    audio: State<'_, crate::audio::AudioService>,
    app: tauri::AppHandle,
    progress: tauri::ipc::Channel<crate::library::local_audio::directory::DirectoryProgress>,
) -> Result<AutoDownloadSettings, AudioError> {
    use crate::{background::Background, library::local_audio::directory::DirectoryProgress};
    let background = app.state::<Background>();
    let _move = background.profile_move_guard()?;
    let _ = progress.send(DirectoryProgress::phase("preparing"));
    background.pause_for_profile_move().await?;
    let result = async {
        let _lease = service
            .maintenance_guard()
            .ok_or(AudioError::DownloadBusy)?;
        audio.end_session().await;
        audio
            .migrate_download_directory(&auth, root, progress)
            .await
    }
    .await;
    if !result
        .as_ref()
        .is_ok_and(|settings| settings.directory_migration_pending)
    {
        background.resume_after_profile_move(&app, auth.data_root.clone());
    }
    result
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
pub(crate) async fn restart_for_directory_migration(
    auth: State<'_, AuthClient>,
    app: tauri::AppHandle,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        let background = app.state::<crate::background::Background>();
        let _move = background.profile_move_guard()?;
        if !background.moving_profile() {
            return Err(AudioError::DownloadBusy);
        }
        let result = crate::library::profile_db::location::relocation::commit_live(&auth).await;
        if let Err(error) = result {
            background.resume_after_profile_move(&app, auth.data_root.clone());
            return Err(error);
        }
        background.allow_profile_restart();
        app.request_restart();
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, app);
        Err(AudioError::AudioUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn cancel_directory_migration(
    auth: State<'_, AuthClient>,
    app: tauri::AppHandle,
) -> Result<AutoDownloadSettings, AudioError> {
    #[cfg(windows)]
    {
        let background = app.state::<crate::background::Background>();
        let _move = background.profile_move_guard()?;
        crate::library::profile_db::location::relocation::cancel(&auth).await?;
        background.resume_after_profile_move(&app, auth.data_root.clone());
        crate::library::local_audio::auto_download::read(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = (auth, app);
        Err(AudioError::AudioUnavailable)
    }
}
