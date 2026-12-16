use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) mod api;
mod device;
pub(crate) mod devices;
#[cfg(test)]
mod fixtures;
pub(crate) mod offline;
mod session_reply;
#[cfg(windows)]
pub(crate) mod vault;

#[cfg(not(windows))]
mod vault {
    use super::{AuthError, Path, Session};

    pub(super) fn load(_: &Path) -> Result<Option<Session>, AuthError> {
        Ok(None)
    }
    pub(super) fn save(_: &Path, _: &Session) -> Result<(), AuthError> {
        Err(AuthError::CredentialStorageUnavailable)
    }
    pub(super) fn invalidate(_: &Path) -> Result<(), AuthError> {
        Err(AuthError::CredentialStorageUnavailable)
    }
    pub(super) fn allow_new_session(_: &Path) -> Result<(), AuthError> {
        Err(AuthError::CredentialStorageUnavailable)
    }
}

pub(crate) use api::{endpoint, send_empty};
use api::{send_json, server_url, valid_token};
pub(crate) use offline::OfflineAccess;
use reqwest::{Client, Url};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum AuthError {
    InvalidServerUrl,
    ValidationFailed,
    AuthInvalidCredentials,
    AuthSessionExpired,
    AuthReauthRequired,
    AccountBlocked,
    DeviceRevoked,
    AuthSessionRevoked,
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
    YandexUnauthorized,
    CollectionDialogUnavailable,
    CredentialStorageUnavailable,
    AccountDeleted,
    #[serde(untagged)]
    RetryAfter {
        code: &'static str,
        retry_after_seconds: u32,
    },
}

impl AuthError {
    pub(crate) fn without_retry_after(self) -> Self {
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

    fn ends_session(self) -> bool {
        matches!(
            self,
            Self::AuthSessionExpired
                | Self::AccountDeleted
                | Self::AccountBlocked
                | Self::DeviceRevoked
                | Self::AuthSessionRevoked
        )
    }

    pub(crate) fn permits_offline_fallback(self) -> bool {
        self.is_unavailable() || self == Self::AuthReauthRequired
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct User {
    pub(crate) id: Uuid,
    pub(crate) username: String,
    pub(crate) role: Role,
    pub(crate) status: Status,
    pub(crate) version: i64,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    User,
    Admin,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Active,
    Blocked,
    MustChangePassword,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ConnectInput {
    pub(crate) server_url: String,
    pub(crate) username: String,
    pub(crate) password: String,
    pub(crate) invite: Option<String>,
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
pub(crate) struct SessionReply {
    pub(crate) user: User,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) offline_grant: Option<String>,
}

#[cfg_attr(windows, derive(Deserialize, Serialize))]
pub(crate) struct Session {
    pub(crate) origin: Url,
    pub(crate) device: Uuid,
    pub(crate) access: Zeroizing<String>,
    refresh: Zeroizing<String>,
    pending_refresh: Option<Uuid>,
    pub(crate) user: User,
    #[cfg_attr(windows, serde(default, skip_serializing_if = "Option::is_none"))]
    offline: Option<OfflineAccess>,
}

pub(crate) struct AuthClient {
    pub(crate) http: Client,
    pub(crate) data_root: PathBuf,
    session: Mutex<Option<Session>>,
    pub(crate) work: crate::profile_work::ProfileWork,
    unreadable_session: AtomicBool,
    network_reauth_required: AtomicBool,
}

impl AuthClient {
    pub(crate) fn new(data_root: PathBuf) -> Result<Self, reqwest::Error> {
        let saved = vault::load(&data_root);
        let unreadable = saved.is_err();
        Ok(Self {
            http: api::client()?,
            data_root,
            session: Mutex::new(saved.ok().flatten()),
            work: Default::default(),
            unreadable_session: AtomicBool::new(unreadable),
            network_reauth_required: AtomicBool::new(false),
        })
    }

    pub(crate) fn network_reauth_required(&self) -> bool {
        self.network_reauth_required.load(Ordering::Relaxed)
    }

    pub(crate) async fn lock_session(&self) -> tokio::sync::MutexGuard<'_, Option<Session>> {
        self.session.lock().await
    }

    #[cfg(all(test, windows))]
    pub(crate) fn session_is_locked(&self) -> bool {
        self.session.try_lock().is_err()
    }

    pub(crate) async fn connect(&self, input: ConnectInput) -> Result<User, AuthError> {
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
            // Do not create a server session that this client cannot persist.
            "android" => return Err(AuthError::CredentialStorageUnavailable),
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
        self.network_reauth_required.store(false, Ordering::Relaxed);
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
        if session.refresh.is_empty() {
            *current = None;
            return Err(AuthError::AuthSessionExpired);
        }
        match session.profile(&self.http, &self.data_root).await {
            Ok(user) => {
                self.network_reauth_required.store(false, Ordering::Relaxed);
                Ok(Some(user))
            }
            Err(AuthError::AuthReauthRequired) if session.can_read_offline() => {
                self.network_reauth_required.store(true, Ordering::Relaxed);
                Ok(Some(session.user.clone()))
            }
            Err(error) if error.is_unavailable() && session.can_read_offline() => {
                Ok(Some(session.user.clone()))
            }
            Err(error) if error.ends_session() || error == AuthError::AuthReauthRequired => {
                let result = session.invalidate_access(&self.data_root);
                *current = None;
                result?;
                if error == AuthError::AuthSessionExpired {
                    Ok(None)
                } else {
                    Err(error)
                }
            }
            // A transport failure is not proof of revocation. Keep credentials
            // for the next successful connection; do not grant offline access
            // to a profile without a valid signed grant.
            Err(error) if error.is_unavailable() => Err(error),
            Err(error) => Err(error),
        }
    }

    async fn logout(&self) -> Result<(), AuthError> {
        let mut current = self.session.lock().await;
        *self.work.yandex.lock().await = Default::default();
        let Some(session) = current.as_mut() else {
            return Ok(());
        };
        if let Err(error) = session.logout(&self.http, &self.data_root).await {
            if !error.ends_session() && !error.permits_offline_fallback() {
                return Err(error);
            }
        }
        let result = session.invalidate_access(&self.data_root);
        *current = None;
        self.network_reauth_required.store(false, Ordering::Relaxed);
        result
    }
}

impl Session {
    pub(crate) fn has_offline_grant(&self) -> bool {
        self.offline.is_some()
    }

    pub(crate) fn can_read_offline(&self) -> bool {
        matches!(self.user.status, Status::Active)
            && self
                .offline
                .as_ref()
                .is_some_and(|offline| offline.allows(self.user.id, self.device))
    }

    fn revoke_offline(&mut self, data_root: &Path) -> Result<(), AuthError> {
        if self.offline.as_mut().is_some_and(OfflineAccess::revoke) {
            if let Err(error) = vault::save(data_root, self) {
                vault::invalidate(data_root)?;
                return Err(error);
            }
        }
        Ok(())
    }

    fn invalidate_access(&mut self, data_root: &Path) -> Result<(), AuthError> {
        if let Some(offline) = self.offline.as_mut() {
            offline.revoke();
        }
        self.access.clear();
        self.refresh.clear();
        vault::invalidate(data_root)
    }

    pub(crate) fn handle_auth_result<T>(
        &mut self,
        data_root: &Path,
        result: Result<T, AuthError>,
    ) -> Result<T, AuthError> {
        if let Some(error) = result.as_ref().err().filter(|error| error.ends_session()) {
            eprintln!("MeowWave: session invalidated by server response: {error:?}");
            self.invalidate_access(data_root)?;
        }
        result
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

    pub(crate) async fn rotate(
        &mut self,
        http: &Client,
        data_root: &Path,
    ) -> Result<(), AuthError> {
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
        let result = send_json(request).await;
        let reply: SessionReply = self.handle_auth_result(data_root, result)?;
        if self.user.id != reply.user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        let next = reply.into_session(self.origin.clone(), self.device, self.offline.as_ref())?;
        if let Err(error) = vault::save(data_root, &next) {
            if !next.can_read_offline() {
                self.invalidate_access(data_root)?;
            }
            return Err(error);
        }
        *self = next;
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn auth_connect(
    state: State<'_, AuthClient>,
    input: ConnectInput,
) -> Result<User, AuthError> {
    state.connect(input).await
}

#[derive(Serialize)]
pub(crate) struct ProfileView {
    #[serde(flatten)]
    user: User,
    network_reauth_required: bool,
}

#[tauri::command]
pub(crate) async fn auth_profile(
    state: State<'_, AuthClient>,
) -> Result<Option<ProfileView>, AuthError> {
    Ok(state.profile().await?.map(|user| ProfileView {
        user,
        network_reauth_required: state.network_reauth_required(),
    }))
}

#[tauri::command]
pub(crate) async fn auth_logout(state: State<'_, AuthClient>) -> Result<(), AuthError> {
    state.logout().await
}

#[cfg(all(test, windows))]
mod tests;

pub(crate) fn require_profile(
    session: &Session,
    origin: &Url,
    account: Uuid,
) -> Result<(), AuthError> {
    if session.user.id != account || &session.origin != origin {
        return Err(AuthError::AuthSessionExpired);
    }
    if !matches!(session.user.status, Status::Active) {
        return Err(AuthError::AuthForbidden);
    }
    Ok(())
}
