//! Profile leases for native operations, with or without opening SQLite.
use sqlx::SqliteConnection;
use std::path::PathBuf;
use tokio::sync::MutexGuard;

use super::{profile_db, AuthClient, AuthError, Session, Url, Uuid};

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

    pub(crate) fn matches(&self, session: &Session) -> bool {
        self.origin == session.origin
            && self.user == session.user.id
            && self.device == session.device
    }
}

pub(crate) struct LocalProfile<'a> {
    _session: MutexGuard<'a, Option<Session>>,
    #[cfg(windows)]
    pub(crate) wake: &'a crate::profile_work::wake::Wake,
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
        let current = state.lock_session().await;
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
        let path = profile_db::profile_path(&state.data_root, &scope.origin, scope.user)?;
        let database = profile_db::open_database(&path).await?;
        Ok(Self {
            _session: current,
            #[cfg(windows)]
            wake: &state.wake,
            scope,
            database,
            #[cfg(windows)]
            path,
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProfileScope {
    pub(crate) path: PathBuf,
    pub(crate) device: Uuid,
}

pub(crate) async fn profile_scope(state: &AuthClient) -> Result<ProfileScope, AuthError> {
    let current = state.lock_session().await;
    let session = current
        .as_ref()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    Ok(ProfileScope {
        path: profile_db::profile_path(&state.data_root, &session.origin, session.user.id)?,
        device: session.device,
    })
}

// A temporary audio file has no catalogue association. Keep its profile
// stable during native open without touching the profile's SQLite database.
pub(crate) struct ProfileLease<'a> {
    _session: tokio::sync::MutexGuard<'a, Option<Session>>,
}

pub(crate) async fn hold_profile_scope<'a>(
    state: &'a AuthClient,
    expected: &ProfileScope,
) -> Result<ProfileLease<'a>, AuthError> {
    let current = state.lock_session().await;
    let session = current
        .as_ref()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_db::profile_path(&state.data_root, &session.origin, session.user.id)?;
    if path != expected.path || session.device != expected.device {
        return Err(AuthError::AuthSessionExpired);
    }
    Ok(ProfileLease { _session: current })
}

#[cfg(test)]
mod tests;
