//! Resolve provider metadata to a standalone catalog identity before requesting
//! bytes. Never assert a match to another recording from a preview or review.
use super::*;
use crate::{library::catalog::external::SourceInput, music::MusicProvider};

pub(crate) async fn materialize_source(
    auth: &AuthClient,
    scope: &ProfileScope,
    source: &SourceInput,
    title: &str,
    duration_ms: Option<u64>,
) -> Result<Uuid, AudioError> {
    if !source.provider.valid_id(&source.external_key)
        || title.trim().is_empty()
        || title.chars().count() > 300
        || title.chars().any(char::is_control)
        || duration_ms.is_some_and(|ms| !(1..=1_205_000).contains(&ms))
    {
        return Err(AudioError::ExternalSourceMissing);
    }
    let body = serde_json::json!({
        "title":title,"artists":[],"version_kind":"unknown",
        "duration_ms":duration_ms,"provenance":"provider_observation",
        "source":source,
    });
    let op_id = Uuid::new_v4().to_string();
    let mut current = auth.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == scope.device
                && profile_path(&auth.data_root, &session.origin, session.user.id)
                    .ok()
                    .as_ref()
                    == Some(&scope.path)
        })
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let recording: Recording = session
        .request_json(auth, "v1/catalog/recordings", 64 * 1024, |url| {
            auth.http
                .post(url)
                .header("Idempotency-Key", &op_id)
                .json(&body)
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    Ok(recording.id)
}

/// Preview/review must receive exactly the selected provider bytes, never a
/// different ready asset of the catalog recording or a guessed source.
pub(crate) async fn exact_source_audio(
    auth: &AuthClient,
    scope: &ProfileScope,
    provider: MusicProvider,
    external_id: &str,
    title: &str,
    duration_ms: u64,
) -> Result<SharedAudio, AudioError> {
    let source = SourceInput {
        provider,
        external_key: external_id.to_owned(),
    };
    let recording = materialize_source(auth, scope, &source, title, Some(duration_ms)).await?;
    let shared = fetch_playback(auth, recording, scope)
        .await?
        .ok_or(AudioError::ExternalAudioUnavailable)?;
    if !shared.provenance.origin.as_ref().is_some_and(|origin| {
        origin.provider == provider.definition().id
            && origin.external_key == external_id
            && origin.confidence
                == meowwave_native_music::audio_provenance::Confidence::VerifiedDescriptor
    }) || duration_ms.abs_diff(shared.duration_ms as u64) > 5000
    {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    Ok(shared)
}

/// Enqueue at most the next-track demand; the current playback slot is separate.
pub(crate) async fn prefetch(
    auth: &AuthClient,
    scope: &ProfileScope,
    recording: Uuid,
) -> Result<bool, AudioError> {
    let mut current = auth.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == scope.device
                && profile_path(&auth.data_root, &session.origin, session.user.id)
                    .ok()
                    .as_ref()
                    == Some(&scope.path)
        })
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let reply: Reply = session
        .request_json(auth, "v1/storage/playback-ticket", 8192, |url| {
            auth.http
                .post(url)
                .json(&serde_json::json!({"recording_id":recording,"prefetch":true}))
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    Ok(reply.grant.is_some())
}
