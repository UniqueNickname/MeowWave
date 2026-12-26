//! Prepare the next track through Storage without opening the audio engine.
use super::{AudioError, AudioService, AuthClient, Uuid};
use crate::library::catalog::storage;
use crate::library::local_profile::profile_scope;

pub(in crate::audio) async fn prefetch_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: u64,
    allow_search: bool,
) -> Result<bool, AudioError> {
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let mut epoch = service.playback_generation();
    if *epoch.borrow() != generation {
        return Ok(false);
    }
    let prepare = async {
        {
            let _picker = service.picker.lock().await;
            let mut profile =
                crate::library::local_audio::LocalAudioProfile::open(auth, Some(&scope.path))
                    .await?;
            if profile.device != scope.device {
                return Ok(false);
            }
            if profile
                .verified_managed_for_playback(recording)
                .await?
                .is_some()
            {
                return Ok(true);
            }
        }
        if !allow_search {
            return Ok(storage::has_available(auth, recording).await);
        }
        storage::external::prefetch(auth, &scope, recording).await
    };
    tokio::select! {
        biased;
        _ = epoch.wait_for(|current| *current != generation) => Ok(false),
        result = prepare => result,
    }
}
