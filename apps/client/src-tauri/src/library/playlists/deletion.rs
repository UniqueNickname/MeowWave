use super::{outbox, AuthClient, AuthError, Playlist, Uuid, PATH, RESPONSE_LIMIT};
use crate::auth::api::ReadProfile;

pub(in crate::library) async fn queue(
    state: &AuthClient,
    playlist_id: Uuid,
    operation_id: Uuid,
    revision: i64,
) -> Result<(), AuthError> {
    let mut profile = {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        match outbox::delete(state, session, playlist_id, operation_id, revision).await {
            Err(AuthError::PlaylistNotFound | AuthError::ServerUnreachable)
                if session.can_read_offline() && !session.access.is_empty() =>
            {
                ReadProfile::new(session)
            }
            result => return result,
        }
    };

    // Radio and ordinary online saves may precede the library cursor. Verify
    // the exact owner-scoped card without importing it into the sync cache.
    let path = format!("{PATH}/{playlist_id}");
    let card: Playlist = profile
        .request(state, &path, RESPONSE_LIMIT, |url| state.http.get(url))
        .await?;
    if card.id != playlist_id || card.creation_status.is_some() {
        return Err(AuthError::UnexpectedResponse);
    }
    if card.revision != revision {
        return Err(AuthError::SyncConflict);
    }

    let current = state.lock_session().await;
    let session = current
        .as_ref()
        .filter(|session| profile.matches(session))
        .ok_or(AuthError::AuthSessionExpired)?;
    outbox::delete_confirmed(state, session, playlist_id, operation_id, revision).await
}
