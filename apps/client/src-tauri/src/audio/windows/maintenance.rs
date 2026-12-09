use super::{AudioError, AudioService, AuthClient, JobRequest, Reply};
use crate::auth::local_audio::retention;

impl AudioService {
    pub(crate) async fn maintain(&self, auth: &AuthClient) -> Result<(), AudioError> {
        // Serialize against all native opens, including manual file selection.
        let _picker = self
            .picker
            .try_lock()
            .map_err(|_| AudioError::AudioUnavailable)?;
        let Reply::LoadedPath(path) = self.call(JobRequest::LoadedPath).await? else {
            return Err(AudioError::AudioUnavailable);
        };
        retention::sweep(auth, path.as_deref()).await
    }
}
