//! Profile-scoped access to local caches. No tokens leave auth.
use sqlx::SqliteConnection;
use tokio::sync::MutexGuard;

use super::{sync_snapshot, AuthClient, AuthError, Session, Url, Uuid};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LocalScope {
    origin: Url,
    user: Uuid,
    pub(crate) device: Uuid,
}

impl LocalScope {
    pub(crate) fn import_scope(&self) -> Uuid {
        Uuid::new_v5(
            &Uuid::NAMESPACE_URL,
            format!("{}\n{}\n{}", self.origin, self.user, self.device).as_bytes(),
        )
    }

    pub(super) fn matches(&self, session: &Session) -> bool {
        self.origin == session.origin
            && self.user == session.user.id
            && self.device == session.device
    }
}

pub(crate) struct LocalProfile<'a> {
    _session: MutexGuard<'a, Option<Session>>,
    pub scope: LocalScope,
    pub database: SqliteConnection,
    #[cfg(windows)]
    pub(crate) path: std::path::PathBuf,
}

impl<'a> LocalProfile<'a> {
    pub(crate) async fn open(
        state: &'a AuthClient,
        expected: Option<&LocalScope>,
    ) -> Result<Self, AuthError> {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        let scope = LocalScope {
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
            #[cfg(windows)]
            path,
        })
    }
}
