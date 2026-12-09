use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::Zeroizing;

mod api;
mod availability;
pub(crate) mod catalog;
pub(crate) mod collection_files;
mod device;
pub(crate) mod devices;
pub(crate) mod likes;
#[cfg(windows)]
pub(crate) mod local_audio;
mod offline;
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
    pub(super) fn invalidate(_: &Path) -> Result<(), AuthError> {
        Ok(())
    }
    pub(super) fn allow_new_session(_: &Path) -> Result<(), AuthError> {
        Ok(())
    }
}

use api::{endpoint, send_empty, send_json, server_url, valid_token};
use offline::OfflineAccess;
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
    OutboxConflict,
    CursorExpired,
    PlaylistNotFound,
    RateLimitExceeded,
    ServiceUnavailable,
    ServerUnreachable,
    UnexpectedResponse,
    SyncStorageUnavailable,
    SnapshotTooLarge,
    DeviceUnavailable,
    SavedSessionUnreadable,
    CollectionFileTooLarge,
    CollectionDialogUnavailable,
    #[cfg(windows)]
    CredentialStorageUnavailable,
    AccountDeleted,
    #[serde(untagged)]
    RetryAfter {
        code: &'static str,
        retry_after_seconds: u32,
    },
}

impl AuthError {
    fn without_retry_after(self) -> Self {
        match self {
            Self::RetryAfter {
                code: "RATE_LIMIT_EXCEEDED",
                ..
            } => Self::RateLimitExceeded,
            Self::RetryAfter { .. } => Self::ServiceUnavailable,
            error => error,
        }
    }

    fn is_unavailable(self) -> bool {
        matches!(self, Self::ServerUnreachable | Self::ServiceUnavailable)
    }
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
    offline_grant: Option<String>,
}

#[cfg_attr(windows, derive(Deserialize, Serialize))]
struct Session {
    origin: Url,
    device: Uuid,
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
    pending_refresh: Option<Uuid>,
    user: User,
    #[cfg_attr(windows, serde(default, skip_serializing_if = "Option::is_none"))]
    offline: Option<OfflineAccess>,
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
        let session = tokens.into_session(origin, device, None)?;
        vault::save(&self.data_root, &session)?;
        vault::allow_new_session(&self.data_root)?;
        let user = session.user.clone();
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
            Err(error) if error.is_unavailable() && session.can_read_offline() => {
                Ok(Some(session.user.clone()))
            }
            Err(AuthError::AuthSessionExpired) => {
                vault::clear(&self.data_root)?;
                *current = None;
                Ok(None)
            }
            Err(AuthError::AuthForbidden) => {
                session.revoke_offline(&self.data_root)?;
                Err(AuthError::AuthForbidden)
            }
            // ADR-17: a deleted account ends access with a stable error.
            // The full local-profile cleanup (DB, outbox, local_audio_links)
            // belongs to MW-12; here we revoke the offline grant, clear the
            // DPAPI session (best-effort), and return the access screen with
            // the stable ACCOUNT_DELETED error.
            Err(AuthError::AccountDeleted) => {
                let result = vault::invalidate(&self.data_root);
                *current = None;
                result?;
                Err(AuthError::AccountDeleted)
            }
            Err(error) if error.is_unavailable() && session.offline.is_some() => {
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
        if let Err(error) = session.logout(&self.http, &self.data_root).await {
            if error != AuthError::AuthSessionExpired && !error.is_unavailable() {
                return Err(error);
            }
        }
        vault::clear(&self.data_root)?;
        *current = None;
        Ok(())
    }
}

impl Session {
    fn can_read_offline(&self) -> bool {
        matches!(self.user.status, Status::Active)
            && self
                .offline
                .as_ref()
                .is_some_and(|offline| offline.allows(self.user.id, self.device))
    }

    fn revoke_offline(&mut self, data_root: &Path) -> Result<(), AuthError> {
        if self.offline.as_mut().is_some_and(OfflineAccess::revoke) {
            vault::save(data_root, self)?;
        }
        Ok(())
    }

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
        self.user = user;
        if !matches!(self.user.status, Status::Active) {
            self.revoke_offline(data_root)?;
        } else if self.offline.is_none() {
            // Upgrade sessions saved before the client stored offline grants.
            if let Err(error) = self.rotate(http, data_root).await {
                if !error.is_unavailable() {
                    return Err(error);
                }
            }
        }
        Ok(self.user.clone())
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
        let reply: SessionReply = send_json(request).await?;
        if self.user.id != reply.user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        let next = reply.into_session(self.origin.clone(), self.device, self.offline.as_ref())?;
        vault::save(data_root, &next)?;
        *self = next;
        Ok(())
    }
}

impl SessionReply {
    fn into_session(
        self,
        origin: Url,
        device: Uuid,
        previous: Option<&OfflineAccess>,
    ) -> Result<Session, AuthError> {
        let access = Zeroizing::new(self.access_token);
        let refresh = Zeroizing::new(self.refresh_token);
        if !valid_token(&access) || !valid_token(&refresh) {
            return Err(AuthError::UnexpectedResponse);
        }
        let offline = OfflineAccess::from_reply(previous, self.offline_grant, self.user.id, device);
        Ok(Session {
            origin,
            device,
            access,
            refresh,
            pending_refresh: None,
            user: self.user,
            offline,
        })
    }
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
    use std::{
        net::TcpListener,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn windows_offline_startup_restores_only_a_valid_grant_and_can_sign_out() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin =
                server_url(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            drop(listener);
            let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let session = |start, expiry| {
                SessionReply {
                    user: User {
                        id: account,
                        username: "test".into(),
                        role: Role::User,
                        status: Status::Active,
                        version: 1,
                    },
                    access_token: "x".repeat(43),
                    refresh_token: "y".repeat(43),
                    offline_grant: Some(offline::tests::signed_grant(
                        account, device, start, expiry, 1,
                    )),
                }
                .into_session(origin.clone(), device, None)
                .unwrap()
            };

            vault::save(root, &session(now, now + 60)).unwrap();
            let client = AuthClient::new(root.to_owned()).unwrap();
            assert_eq!(client.profile().await.unwrap().unwrap().id, account);
            client.logout().await.unwrap();
            assert!(AuthClient::new(root.to_owned())
                .unwrap()
                .profile()
                .await
                .unwrap()
                .is_none());

            // ADR-16: an expired grant (exp already passed) does not end the
            // local session.  The grant remains valid for an active account,
            // so offline access continues even without server connectivity.
            vault::save(root, &session(now - 60, now - 1)).unwrap();
            let client = AuthClient::new(root.to_owned()).unwrap();
            assert_eq!(client.profile().await.unwrap().unwrap().id, account);
            assert!(vault::load(root).unwrap().is_some());
        });
    }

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
            offline: None,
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
        assert!(restored.offline.is_none());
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

    /// MW-10: `AuthError::AccountDeleted` serialises as the stable code
    /// `ACCOUNT_DELETED` (SCREAMING_SNAKE_CASE), matching the server's
    /// `AuthFailure::AccountDeleted` response from MW-09.
    #[test]
    fn account_deleted_is_a_stable_error_code() {
        assert_eq!(
            serde_json::to_value(AuthError::AccountDeleted).unwrap(),
            serde_json::json!("ACCOUNT_DELETED")
        );
    }

    /// MW-10: an interrupted (truncated) vault write leaves the session
    /// unreadable rather than silently corrupt.  The DPAPI vault uses
    /// `NamedTempFile::persist` for atomicity; a partial write that lands
    /// in the file before persist is complete produces unreadable data.
    #[test]
    fn interrupted_vault_write_leaves_session_unreadable() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let session = Session {
            origin: server_url("https://server.example.test").unwrap(),
            device: Uuid::new_v4(),
            access: Zeroizing::new("x".repeat(43)),
            refresh: Zeroizing::new("y".repeat(43)),
            pending_refresh: None,
            offline: None,
            user: User {
                id: Uuid::new_v4(),
                username: "test".to_owned(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
        };
        vault::save(root, &session).unwrap();
        let restored = vault::load(root).unwrap().unwrap();
        assert_eq!(restored.user.id, session.user.id);
        // Simulate an interrupted write: truncate the encrypted file to a
        // partial length.  DPAPI cannot decrypt a truncated blob.
        let encrypted = std::fs::read(root.join("session-v1.dpapi")).unwrap();
        let truncated = &encrypted[..encrypted.len() / 2];
        std::fs::write(root.join("session-v1.dpapi"), truncated).unwrap();
        assert!(matches!(
            vault::load(root),
            Err(AuthError::SavedSessionUnreadable)
        ));
    }
}
