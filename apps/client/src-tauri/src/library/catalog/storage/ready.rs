use super::*;

/// Distinguish an unavailable shared copy from a failed server request. An
/// explicit quality upgrade must not silently switch to client acquisition on
/// a transport error or after changing accounts.
pub(crate) async fn ready_digest(
    state: &AuthClient,
    expected: &ProfileScope,
    recording: Uuid,
) -> Result<Option<String>, AudioError> {
    Ok(ready_grant(state, expected, recording)
        .await?
        .map(|grant| grant.object_key))
}

pub(crate) async fn has_non_flac(
    state: &AuthClient,
    expected: &ProfileScope,
    recording: Uuid,
) -> bool {
    matches!(ready_grant(state, expected, recording).await, Ok(Some(grant)) if grant.mime_type != "audio/flac")
}

pub(crate) async fn imported_flac(
    state: &AuthClient,
    expected: &ProfileScope,
    recording: Uuid,
) -> Result<Option<String>, AudioError> {
    Ok(ready_grant(state, expected, recording)
        .await?
        .filter(|grant| grant.local_file && grant.mime_type == "audio/flac")
        .map(|grant| grant.object_key))
}

async fn ready_grant(
    state: &AuthClient,
    expected: &ProfileScope,
    recording: Uuid,
) -> Result<Option<Grant>, AudioError> {
    let mut current = state.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == expected.device
                && profile_path(&state.data_root, &session.origin, session.user.id)
                    .ok()
                    .as_ref()
                    == Some(&expected.path)
        })
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let reply: Reply = session
        .request_json(state, "v1/storage/read-ticket", 8192, |url| {
            state
                .http
                .post(url)
                .json(&serde_json::json!({"recording_id": recording}))
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    Ok(reply.grant)
}
