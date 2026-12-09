//! Profile-scoped access to the lyrics cache. No tokens leave auth.
use sqlx::SqliteConnection;
use tokio::sync::MutexGuard;

use super::{sync_snapshot, AuthClient, AuthError, Session, Url, Uuid};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LyricsScope {
    origin: Url,
    user: Uuid,
    device: Uuid,
}

pub(crate) struct LyricsProfile<'a> {
    _session: MutexGuard<'a, Option<Session>>,
    pub scope: LyricsScope,
    pub database: SqliteConnection,
}

impl<'a> LyricsProfile<'a> {
    pub(crate) async fn open(
        state: &'a AuthClient,
        expected: Option<&LyricsScope>,
    ) -> Result<Self, AuthError> {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        let scope = LyricsScope {
            origin: session.origin.clone(),
            user: session.user.id,
            device: session.device,
        };
        if expected.is_some_and(|expected| *expected != scope) {
            return Err(AuthError::AuthSessionExpired);
        }
        let path = sync_snapshot::profile_path(&state.data_root, &scope.origin, scope.user);
        let database = sync_snapshot::open_database(&path).await?;
        Ok(Self {
            _session: current,
            scope,
            database,
        })
    }
}
