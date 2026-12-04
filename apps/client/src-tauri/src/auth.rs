use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::Zeroizing;

mod api;
pub(crate) mod catalog;
mod device;
pub(crate) mod devices;
pub(crate) mod playlists;
pub(crate) mod sync_snapshot;
#[cfg(windows)]
mod vault;

#[cfg(not(windows))]
mod vault {
    use super::{AuthError, Path, Session};

    pub(super) fn load(_: &Path) -> Result<Option<Session>, AuthError> {
        Ok(None)
    }
    pub(super) fn save(_: &Path, _: &Session) -> Result<(), AuthError> {
        Ok(())
    }
    pub(super) fn clear(_: &Path) -> Result<(), AuthError> {
        Ok(())
    }
}

use api::{endpoint, send_empty, send_json, server_url, valid_token};
use reqwest::{Client, Url};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AuthError {
    InvalidServerUrl,
    ValidationFailed,
    AuthInvalidCredentials,
    AuthSessionExpired,
    AuthForbidden,
    AuthUsernameTaken,
    AuthAlreadyConnected,
    DeviceNotFound,
    SyncConflict,
    RateLimitExceeded,
    ServiceUnavailable,
    ServerUnreachable,
    UnexpectedResponse,
    SyncStorageUnavailable,
    SnapshotTooLarge,
    DeviceUnavailable,
    SavedSessionUnreadable,
    #[cfg(windows)]
    CredentialStorageUnavailable,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct User {
    id: Uuid,
    username: String,
    role: Role,
    status: Status,
    version: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    User,
    Admin,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Active,
    Blocked,
    MustChangePassword,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConnectInput {
    server_url: String,
    username: String,
    password: String,
    invite: Option<String>,
}

#[derive(Serialize)]
struct ConnectRequest<'a> {
    username: &'a str,
    password: &'a str,
    device: DeviceInput,
    #[serde(skip_serializing_if = "Option::is_none")]
    invite: Option<&'a str>,
}

#[derive(Serialize)]
struct DeviceInput {
    id: Uuid,
    name: &'static str,
    platform: &'static str,
}

#[derive(Deserialize)]
struct SessionReply {
    user: User,
    access_token: String,
    refresh_token: String,
}

#[cfg_attr(windows, derive(Deserialize, Serialize))]
struct Session {
    origin: Url,
    device: Uuid,
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
    pending_refresh: Option<Uuid>,
    user: User,
    #[cfg_attr(windows, serde(skip))]
    verified_at: Option<Instant>,
}

pub(crate) struct AuthClient {
    http: Client,
    data_root: PathBuf,
    session: Mutex<Option<Session>>,
    snapshot: Mutex<()>,
    unreadable_session: AtomicBool,
}

impl AuthClient {
    pub(crate) fn new(data_root: PathBuf) -> Result<Self, reqwest::Error> {
        let saved = vault::load(&data_root);
        let unreadable = saved.is_err();
        Ok(Self {
            http: api::client()?,
            data_root,
            session: Mutex::new(saved.ok().flatten()),
            snapshot: Mutex::new(()),
            unreadable_session: AtomicBool::new(unreadable),
        })
    }

    async fn connect(&self, input: ConnectInput) -> Result<User, AuthError> {
        let password = Zeroizing::new(input.password);
        let invite = input.invite.map(Zeroizing::new);
        let origin = server_url(&input.server_url)?;
        if !(1..=128).contains(&input.username.chars().count())
            || input.username.trim() != input.username
            || input.username.chars().any(char::is_control)
            || !(12..=128).contains(&password.chars().count())
            || invite.as_ref().is_some_and(|code| !valid_token(code))
        {
            return Err(AuthError::ValidationFailed);
        }
        let (platform, name) = match std::env::consts::OS {
            "windows" => ("windows", "MeowWave for Windows"),
            "android" => ("android", "MeowWave for Android"),
            _ => return Err(AuthError::DeviceUnavailable),
        };
        let mut current = self.session.lock().await;
        if current.is_some() {
            return Err(AuthError::AuthAlreadyConnected);
        }
        let installation =
            device::installation_id(&self.data_root).map_err(|_| AuthError::DeviceUnavailable)?;
        let device = device::account_device(installation, &origin, &input.username);
        let route = if invite.is_some() {
            "v1/auth/register"
        } else {
            "v1/auth/login"
        };
        let body = ConnectRequest {
            username: &input.username,
            password: &password,
            device: DeviceInput {
                id: device,
                name,
                platform,
            },
            invite: invite.as_ref().map(|code| code.as_str()),
        };
        let tokens: SessionReply =
            send_json(self.http.post(endpoint(&origin, route)?).json(&body)).await?;
        let (access, refresh, user) = split_session(tokens)?;
        let session = Session {
            origin,
            device,
            access,
            refresh,
            pending_refresh: None,
            user: user.clone(),
            verified_at: Some(Instant::now()),
        };
        vault::save(&self.data_root, &session)?;
        *current = Some(session);
        Ok(user)
    }

    async fn profile(&self) -> Result<Option<User>, AuthError> {
        let mut current = self.session.lock().await;
        let Some(session) = current.as_mut() else {
            return if self.unreadable_session.swap(false, Ordering::Relaxed) {
                Err(AuthError::SavedSessionUnreadable)
            } else {
                Ok(None)
            };
        };
        match session.profile(&self.http, &self.data_root).await {
            Ok(user) => Ok(Some(user)),
            Err(AuthError::AuthSessionExpired) => {
                vault::clear(&self.data_root)?;
                *current = None;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn logout(&self) -> Result<(), AuthError> {
        let mut current = self.session.lock().await;
        let Some(session) = current.as_mut() else {
            return Ok(());
        };
        match session.logout(&self.http, &self.data_root).await {
            Ok(()) | Err(AuthError::AuthSessionExpired) => {
                vault::clear(&self.data_root)?;
                *current = None;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Session {
    async fn profile(&mut self, http: &Client, data_root: &Path) -> Result<User, AuthError> {
        let url = endpoint(&self.origin, "v1/me")?;
        let user: User = match send_json(http.get(url).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http, data_root).await?;
                self.user.clone()
            }
            result => result?,
        };
        if self.user.id != user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        self.user = user.clone();
        self.verified_at = Some(Instant::now());
        Ok(user)
    }

    async fn logout(&mut self, http: &Client, data_root: &Path) -> Result<(), AuthError> {
        let url = endpoint(&self.origin, "v1/auth/logout")?;
        match send_empty(http.post(url.clone()).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http, data_root).await?;
                send_empty(http.post(url).bearer_auth(self.access.as_str())).await
            }
            result => result,
        }
    }

    async fn rotate(&mut self, http: &Client, data_root: &Path) -> Result<(), AuthError> {
        let request_id = match self.pending_refresh {
            Some(request_id) => request_id,
            None => {
                let request_id = Uuid::new_v4();
                self.pending_refresh = Some(request_id);
                if let Err(error) = vault::save(data_root, self) {
                    self.pending_refresh = None;
                    return Err(error);
                }
                request_id
            }
        };
        let request =
            http.post(endpoint(&self.origin, "v1/auth/refresh")?)
                .json(&serde_json::json!({
                    "refresh_token": self.refresh.as_str(),
                    "device_id": self.device,
                    "request_id": request_id,
                }));
        let (access, refresh, user) = split_session(send_json(request).await?)?;
        if self.user.id != user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        let next = Session {
            origin: self.origin.clone(),
            device: self.device,
            access,
            refresh,
            user,
            verified_at: Some(Instant::now()),
            pending_refresh: None,
        };
        vault::save(data_root, &next)?;
        *self = next;
        Ok(())
    }
}

fn split_session(
    reply: SessionReply,
) -> Result<(Zeroizing<String>, Zeroizing<String>, User), AuthError> {
    let access = Zeroizing::new(reply.access_token);
    let refresh = Zeroizing::new(reply.refresh_token);
    if !valid_token(&access) || !valid_token(&refresh) {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok((access, refresh, reply.user))
}

#[tauri::command]
pub(crate) async fn auth_connect(
    state: State<'_, AuthClient>,
    input: ConnectInput,
) -> Result<User, AuthError> {
    state.connect(input).await
}

#[tauri::command]
pub(crate) async fn auth_profile(state: State<'_, AuthClient>) -> Result<Option<User>, AuthError> {
    state.profile().await
}

#[tauri::command]
pub(crate) async fn auth_logout(state: State<'_, AuthClient>) -> Result<(), AuthError> {
    state.logout().await
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_vault_encrypts_and_restores_the_session_and_pending_refresh() {
        let directory = tempfile::tempdir().unwrap();
        let refresh = "synthetic_windows_refresh_token_value_00001";
        assert!(valid_token(refresh));
        let session = Session {
            origin: server_url("https://server.example.test").unwrap(),
            device: Uuid::new_v4(),
            access: Zeroizing::new("x".repeat(43)),
            refresh: Zeroizing::new(refresh.to_owned()),
            pending_refresh: Some(Uuid::new_v4()),
            verified_at: Some(Instant::now()),
            user: User {
                id: Uuid::new_v4(),
                username: "test listener".to_owned(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
        };
        assert!(vault::load(directory.path()).unwrap().is_none());
        vault::save(directory.path(), &session).unwrap();
        let encrypted = std::fs::read(directory.path().join("session-v1.dpapi")).unwrap();
        assert!(!encrypted
            .windows(refresh.len())
            .any(|part| part == refresh.as_bytes()));
        let restored = vault::load(directory.path()).unwrap().unwrap();
        assert_eq!(restored.origin, session.origin);
        assert_eq!(restored.refresh.as_str(), refresh);
        assert_eq!(restored.user.id, session.user.id);
        assert_eq!(restored.pending_refresh, session.pending_refresh);
        assert!(restored.verified_at.is_none());
        vault::clear(directory.path()).unwrap();
        assert!(vault::load(directory.path()).unwrap().is_none());
        std::fs::write(
            directory.path().join("session-v1.dpapi"),
            b"broken DPAPI data",
        )
        .unwrap();
        assert!(matches!(
            vault::load(directory.path()),
            Err(AuthError::SavedSessionUnreadable)
        ));
    }
}
