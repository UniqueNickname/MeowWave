use std::path::Path;

use serde::{Deserialize, Serialize};
use tauri::{Manager, State};
use tokio::sync::Mutex;
use uuid::Uuid;
use zeroize::Zeroizing;

mod api;
mod device;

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
    RateLimitExceeded,
    ServiceUnavailable,
    ServerUnreachable,
    UnexpectedResponse,
    DeviceUnavailable,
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

struct Session {
    origin: Url,
    device: Uuid,
    access: Zeroizing<String>,
    refresh: Zeroizing<String>,
    pending_refresh: Option<Uuid>,
    user: User,
}

pub(crate) struct AuthClient {
    http: Client,
    session: Mutex<Option<Session>>,
}

impl AuthClient {
    pub(crate) fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: api::client()?,
            session: Mutex::new(None),
        })
    }

    async fn connect(&self, input: ConnectInput, data_root: &Path) -> Result<User, AuthError> {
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
            device::installation_id(data_root).map_err(|_| AuthError::DeviceUnavailable)?;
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
        *current = Some(Session {
            origin,
            device,
            access,
            refresh,
            pending_refresh: None,
            user: user.clone(),
        });
        Ok(user)
    }

    async fn profile(&self) -> Result<Option<User>, AuthError> {
        let mut current = self.session.lock().await;
        let Some(session) = current.as_mut() else {
            return Ok(None);
        };
        match session.profile(&self.http).await {
            Ok(user) => Ok(Some(user)),
            Err(AuthError::AuthSessionExpired) => {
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
        match session.logout(&self.http).await {
            Ok(()) | Err(AuthError::AuthSessionExpired) => {
                *current = None;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }
}

impl Session {
    async fn profile(&mut self, http: &Client) -> Result<User, AuthError> {
        let url = endpoint(&self.origin, "v1/me")?;
        let user: User = match send_json(http.get(url).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http).await?;
                self.user.clone()
            }
            result => result?,
        };
        if self.user.id != user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        self.user = user.clone();
        Ok(user)
    }

    async fn logout(&mut self, http: &Client) -> Result<(), AuthError> {
        let url = endpoint(&self.origin, "v1/auth/logout")?;
        match send_empty(http.post(url.clone()).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http).await?;
                send_empty(http.post(url).bearer_auth(self.access.as_str())).await
            }
            result => result,
        }
    }

    async fn rotate(&mut self, http: &Client) -> Result<(), AuthError> {
        let request_id = *self.pending_refresh.get_or_insert_with(Uuid::new_v4);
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
        self.access = access;
        self.refresh = refresh;
        self.user = user;
        self.pending_refresh = None;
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
    app: tauri::AppHandle,
    state: State<'_, AuthClient>,
    input: ConnectInput,
) -> Result<User, AuthError> {
    let data_root = app
        .path()
        .app_data_dir()
        .map_err(|_| AuthError::DeviceUnavailable)?;
    state.connect(input, &data_root).await
}

#[tauri::command]
pub(crate) async fn auth_profile(state: State<'_, AuthClient>) -> Result<Option<User>, AuthError> {
    state.profile().await
}

#[tauri::command]
pub(crate) async fn auth_logout(state: State<'_, AuthClient>) -> Result<(), AuthError> {
    state.logout().await
}
