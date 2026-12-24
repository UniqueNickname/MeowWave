use std::{
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

use super::{Action, AuthClient, AuthError};
use crate::{
    auth::{vault::crypt, Session, Status},
    library::profile_db::profile_path,
    profile_work::Owner,
};

mod oauth;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    id: String,
    title: String,
}

impl Channel {
    fn valid(&self) -> bool {
        self.id.len() == 24
            && self.id.starts_with("UC")
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            && !self.title.is_empty()
            && self.title.chars().count() <= 200
            && !self.title.chars().any(char::is_control)
    }
}

fn owner(session: &Session) -> Owner {
    Owner(session.origin.clone(), session.user.id, session.device)
}

fn active_owner(session: Option<&Session>) -> Result<Owner, AuthError> {
    session
        .filter(|s| matches!(s.user.status, Status::Active) && !s.access.is_empty())
        .map(owner)
        .ok_or(AuthError::AuthSessionExpired)
}

fn path(root: &Path, owner: &Owner) -> PathBuf {
    profile_path(root, &owner.0, owner.1)
        .with_file_name(format!("youtube-channel-{}.dpapi", owner.2))
}

fn load(root: &Path, owner: &Owner) -> Result<Option<Channel>, AuthError> {
    let file = match std::fs::File::open(path(root, owner)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(AuthError::SavedSessionUnreadable),
    };
    let mut bytes = Vec::new();
    file.take(16 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AuthError::SavedSessionUnreadable)?;
    let plaintext = crypt(&mut bytes, false).map_err(|_| AuthError::SavedSessionUnreadable)?;
    let channel: Channel =
        serde_json::from_slice(&plaintext).map_err(|_| AuthError::SavedSessionUnreadable)?;
    if !channel.valid() {
        return Err(AuthError::SavedSessionUnreadable);
    }
    Ok(Some(channel))
}

fn save(root: &Path, owner: &Owner, channel: &Channel) -> Result<(), AuthError> {
    if !channel.valid() {
        return Err(AuthError::UnexpectedResponse);
    }
    let path = path(root, owner);
    let dir = path
        .parent()
        .ok_or(AuthError::CredentialStorageUnavailable)?;
    std::fs::create_dir_all(dir).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut plaintext = Zeroizing::new(
        serde_json::to_vec(channel).map_err(|_| AuthError::CredentialStorageUnavailable)?,
    );
    let encrypted =
        crypt(&mut plaintext, true).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut file =
        NamedTempFile::new_in(dir).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.write_all(&encrypted)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.as_file()
        .sync_all()
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.persist(path)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    Ok(())
}

fn remove(root: &Path, owner: &Owner) -> Result<(), AuthError> {
    match std::fs::remove_file(path(root, owner)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AuthError::CredentialStorageUnavailable),
    }
}

pub(super) async fn handle(state: &AuthClient, action: Action) -> Result<Value, AuthError> {
    let current = state.lock_session().await;
    let owner = active_owner(current.as_ref())?;
    let mut pending = state.work.youtube_account.lock().await;
    match action {
        Action::Status => Ok(
            json!({"supported": true, "configured": oauth::Config::read().is_some(), "channel": load(&state.data_root, &owner)?}),
        ),
        Action::Cancel | Action::Disconnect => {
            if pending.as_ref().is_some_and(|(active, _)| active == &owner) {
                if let Some((_, cancel)) = pending.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
            }
            if matches!(action, Action::Disconnect) {
                remove(&state.data_root, &owner)?;
            }
            Ok(json!({}))
        }
        Action::Connect => {
            let config = oauth::Config::read().ok_or(AuthError::ValidationFailed)?;
            if let Some((_, old)) = pending.take() {
                old.store(true, Ordering::Relaxed);
            }
            let cancel = Arc::new(AtomicBool::new(false));
            *pending = Some((owner.clone(), cancel.clone()));
            drop(pending);
            drop(current);
            let result = oauth::connect(&state.http, config, cancel.clone()).await;
            let current = state.lock_session().await;
            let mut pending = state.work.youtube_account.lock().await;
            // A navigation, disconnect, newer attempt or profile change must
            // never publish the late result in a different account.
            if !pending
                .as_ref()
                .is_some_and(|(active, token)| active == &owner && Arc::ptr_eq(token, &cancel))
            {
                return Err(AuthError::ValidationFailed);
            }
            pending.take();
            if cancel.load(Ordering::Relaxed) || active_owner(current.as_ref())? != owner {
                return Err(AuthError::AuthSessionExpired);
            }
            let channel = result?;
            save(&state.data_root, &owner, &channel)?;
            Ok(json!({"channel":channel}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_link_is_profile_scoped_and_contains_no_credentials() {
        let root = tempfile::tempdir().unwrap();
        let origin = reqwest::Url::parse("https://example.test/").unwrap();
        let a = Owner(origin.clone(), uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        let b = Owner(origin, uuid::Uuid::new_v4(), a.2);
        let channel = Channel {
            id: "UC1234567890123456789012".into(),
            title: "Synthetic channel".into(),
        };
        save(root.path(), &a, &channel).unwrap();
        assert_eq!(load(root.path(), &a).unwrap().unwrap().title, channel.title);
        assert!(load(root.path(), &b).unwrap().is_none());
        assert_eq!(
            serde_json::to_value(channel)
                .unwrap()
                .as_object()
                .unwrap()
                .len(),
            2
        );
        remove(root.path(), &a).unwrap();
        assert!(load(root.path(), &a).unwrap().is_none());
    }
}
