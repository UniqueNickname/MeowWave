use uuid::Uuid;

use super::{AudioError, AudioService, AuthClient, JobRequest, Reply};
use crate::library::local_audio::retention;

impl AudioService {
    pub(crate) async fn migrate_download_directory(
        &self,
        auth: &AuthClient,
        root: Option<String>,
        progress: tauri::ipc::Channel<crate::library::local_audio::directory::DirectoryProgress>,
    ) -> Result<bool, AudioError> {
        let _picker = self
            .picker
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        self.control(crate::audio::Action::Stop { media_from: None })
            .await?;
        crate::library::local_audio::directory::change(auth, root, progress).await
    }

    pub(crate) async fn remove_managed(
        &self,
        auth: &AuthClient,
        recording: Uuid,
    ) -> Result<(), AudioError> {
        let _picker = self
            .picker
            .try_lock()
            .map_err(|_| AudioError::AudioUnavailable)?;
        let Reply::LoadedPath(path) = self.call(JobRequest::LoadedPath).await? else {
            return Err(AudioError::AudioUnavailable);
        };
        retention::remove_managed(auth, recording, path.as_deref()).await
    }

    pub(crate) async fn maintain(&self, auth: &AuthClient) -> Result<(), AudioError> {
        // Serialize against local file opens, including manual file selection.
        let _picker = self
            .picker
            .try_lock()
            .map_err(|_| AudioError::AudioUnavailable)?;
        let Reply::LoadedPath(path) = self.call(JobRequest::LoadedPath).await? else {
            return Err(AudioError::AudioUnavailable);
        };
        let scope = crate::library::local_profile::profile_scope(auth)
            .await
            .ok();
        self.recent_audio.lock().await.prune(scope.as_ref());
        retention::sweep(auth, path.as_deref()).await
    }
}
