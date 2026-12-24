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
pub(crate) mod collection_reads;
#[cfg(windows)]
mod desktop_proof;
mod device;
pub(crate) mod devices;
#[cfg(test)]
mod fixtures;
pub(crate) use crate::offline_access as offline;
pub(crate) mod pairing;
mod server_info;
mod session;
mod session_reply;
pub(crate) mod username;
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
    DesktopEnrollmentRequired,
    PairingUnavailable,
    PairingEndpointInvalid,
    PairingServerMismatch,
    DeviceNotFound,
    SyncConflict,
    OutboxConflict,
    CursorExpired,
    PlaylistNotFound,
    ArtistNotFound,
    TrackNotFound,
    ImportPreviewNotFound,
    ImportPreviewExpired,
    ImportAlreadyApplied,
    IdempotencyMismatch,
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
    pub(crate) desktop_enrollment: Option<String>,
}

#[derive(Serialize)]
struct ConnectRequest<'a> {
    username: &'a str,
    password: &'a str,
    device: DeviceInput,
    #[serde(skip_serializing_if = "Option::is_none")]
    invite: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_proof: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_enrollment: Option<&'a str>,
}

#[derive(Serialize)]
struct DeviceInput {
    id: Uuid,
    name: &'static str,
    platform: &'static str,
    installation_id: Uuid,
    origin: String,
}

#[derive(Deserialize)]
pub(crate) struct SessionReply {
    pub(crate) user: User,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) offline_grant: Option<String>,
    pub(crate) device_id: Option<Uuid>,
    pub(crate) desktop_authorized: Option<bool>,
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
    pub(crate) desktop_authorized: Option<bool>,
    #[cfg_attr(windows, serde(default, skip_serializing_if = "Option::is_none"))]
    pub(crate) desktop_proof_ready: Option<bool>,
    #[cfg_attr(windows, serde(skip))]
    desktop_key_checked: bool,
    #[cfg_attr(windows, serde(default, skip_serializing_if = "Option::is_none"))]
    offline: Option<OfflineAccess>,
}

pub(crate) struct AuthClient {
    pub(crate) http: Client,
    pub(crate) collection_reads: collection_reads::CollectionReads,
    pub(crate) data_root: PathBuf,
    session: Mutex<Option<Session>>,
    pub(crate) work: crate::profile_work::ProfileWork,
    #[cfg(windows)]
    pub(crate) wake: crate::profile_work::wake::Wake,
    unreadable_session: AtomicBool,
    network_reauth_required: AtomicBool,
}

impl AuthClient {
    pub(crate) fn new(data_root: PathBuf) -> Result<Self, reqwest::Error> {
        let saved = vault::load(&data_root);
        let unreadable = saved.is_err();
        Ok(Self {
            http: api::client()?,
            collection_reads: Default::default(),
            data_root,
            session: Mutex::new(saved.ok().flatten()),
            work: Default::default(),
            #[cfg(windows)]
            wake: Default::default(),
            unreadable_session: AtomicBool::new(unreadable),
            network_reauth_required: AtomicBool::new(false),
        })
    }

    pub(crate) fn network_reauth_required(&self) -> bool {
        self.network_reauth_required.load(Ordering::Relaxed)
    }

    pub(crate) async fn profile_view(&self, user: User) -> ProfileView {
        let current = self.session.lock().await;
        let session = current.as_ref().filter(|s| s.user.id == user.id);
        ProfileView {
            user,
            network_reauth_required: self.network_reauth_required(),
            desktop_authorized: session.and_then(|s| s.desktop_authorized),
            desktop_proof_ready: session.and_then(|s| s.desktop_proof_ready),
        }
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
        let enrollment = input.desktop_enrollment.map(Zeroizing::new);
        let origin = server_url(&input.server_url)?;
        if !(1..=128).contains(&input.username.chars().count())
            || input.username.trim() != input.username
            || input.username.chars().any(char::is_control)
            || !(12..=128).contains(&password.chars().count())
            || invite.as_ref().is_some_and(|code| !valid_token(code))
            || enrollment.as_ref().is_some_and(|code| !valid_token(code))
            || (invite.is_some() && enrollment.is_some())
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
        #[cfg(windows)]
        let proof = if invite.is_none() {
            desktop_proof::login_proof(&self.http, &self.data_root, &origin, enrollment.is_some())
                .await?
        } else {
            None
        };
        #[cfg(not(windows))]
        let proof: Option<Zeroizing<String>> = None;
        let body = ConnectRequest {
            username: &input.username,
            password: &password,
            device: DeviceInput {
                id: device,
                name,
                platform,
                installation_id: installation,
                origin: origin.to_string(),
            },
            invite: invite.as_ref().map(|code| code.as_str()),
            desktop_proof: proof.as_ref().map(|key| key.as_str()),
            desktop_enrollment: enrollment.as_ref().map(|code| code.as_str()),
        };
        let tokens: SessionReply =
            match send_json(self.http.post(endpoint(&origin, route)?).json(&body)).await {
                Err(AuthError::AuthForbidden) if proof.is_some() && enrollment.is_none() => {
                    return Err(AuthError::DesktopEnrollmentRequired)
                }
                result => result?,
            };
        let device = tokens.device_id.unwrap_or(device);
        let mut session = tokens.into_session(origin, device, None)?;
        if proof.is_some() && session.desktop_authorized == Some(true) {
            session.desktop_proof_ready = Some(true);
            session.desktop_key_checked = true;
        }
        vault::save(&self.data_root, &session)?;
        vault::allow_new_session(&self.data_root)?;
        let user = session.user.clone();
        *current = Some(session);
        self.network_reauth_required.store(false, Ordering::Relaxed);
        #[cfg(windows)]
        {
            self.wake.connection(false);
            self.wake.profile_changed();
        }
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
        let result = session.profile(&self.http, &self.data_root).await;
        #[cfg(windows)]
        self.note_transport(&result);
        match result {
            Ok(user) => {
                let reauthenticated = self.network_reauth_required.swap(false, Ordering::Relaxed);
                #[cfg(windows)]
                if reauthenticated {
                    self.wake.profile_changed();
                }
                #[cfg(not(windows))]
                let _ = reauthenticated;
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
                #[cfg(windows)]
                self.wake.profile_changed();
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

    #[cfg(windows)]
    pub(crate) fn note_transport<T>(&self, result: &Result<T, AuthError>) {
        match result {
            Ok(_) => self.wake.connection(false),
            Err(AuthError::ServerUnreachable) => self.wake.connection(true),
            _ => {}
        }
    }

    async fn logout(&self) -> Result<(), AuthError> {
        #[cfg(windows)]
        let _suspended = self.wake.switching_profile();
        let mut current = self.session.lock().await;
        *self.work.yandex.lock().await = Default::default();
        #[cfg(windows)]
        if let Some((_, cancel)) = self.work.youtube_account.lock().await.take() {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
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

#[tauri::command]
pub(crate) async fn auth_connect(
    state: State<'_, AuthClient>,
    input: ConnectInput,
) -> Result<ProfileView, AuthError> {
    let user = state.connect(input).await?;
    Ok(state.profile_view(user).await)
}

#[derive(Serialize)]
pub(crate) struct ProfileView {
    #[serde(flatten)]
    user: User,
    network_reauth_required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_authorized: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    desktop_proof_ready: Option<bool>,
}

#[tauri::command]
pub(crate) async fn auth_profile(
    state: State<'_, AuthClient>,
) -> Result<Option<ProfileView>, AuthError> {
    match state.profile().await? {
        Some(user) => Ok(Some(state.profile_view(user).await)),
        None => Ok(None),
    }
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
