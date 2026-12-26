//! Explicit restart/cancellation for a pending profile relocation.
use super::{AudioError, AuthClient, AutoDownloadSettings};
use tauri::State;

#[tauri::command]
pub(crate) async fn restart_for_directory_migration(
    auth: State<'_, AuthClient>,
    app: tauri::AppHandle,
) -> Result<(), AudioError> {
    #[cfg(windows)]
    {
        crate::library::profile_db::location::relocation::may_restart(&auth).await?;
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
) -> Result<AutoDownloadSettings, AudioError> {
    #[cfg(windows)]
    {
        crate::library::profile_db::location::relocation::cancel(&auth).await?;
        crate::library::local_audio::auto_download::read(&auth).await
    }
    #[cfg(not(windows))]
    {
        let _ = auth;
        Err(AudioError::AudioUnavailable)
    }
}
