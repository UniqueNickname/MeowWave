use std::{
    io,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Argon2,
};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    desktop_trust,
    devices::{list_devices, revoke_device},
    invites::create_invite,
    normalize_username, now_ms,
    offline_grant::OfflineGrant,
    pairing::{self, PairingLimits},
    password::change_password,
    refresh::refresh,
    registration::register,
    server_info,
    session::{current_user, logout},
    username::change_username,
    valid_password, User,
};
use crate::rate_limit::LoginAttempts;

const ACCESS_TTL_MS: i64 = 15 * 60 * 1000;
const REFRESH_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub(super) struct AuthState {
    pub(super) database: SqlitePool,
    pub(super) grant: Arc<OfflineGrant>,
    pub(super) refresh_cipher: XChaCha20Poly1305,
    pub(super) invite_cipher: XChaCha20Poly1305,
    pub(super) device_cursor: XChaCha20Poly1305,
    pub(super) pairing_cipher: XChaCha20Poly1305,
    pub(super) pairing_limits: Mutex<PairingLimits>,
    pub(super) password_checks: Arc<PasswordChecks>,
    dummy_hash: Arc<str>,
}

pub(crate) struct PasswordChecks {
    attempts: Mutex<LoginAttempts>,
    checks: Arc<Semaphore>,
}

impl Default for PasswordChecks {
    fn default() -> Self {
        Self {
            attempts: Mutex::default(),
            checks: Arc::new(Semaphore::new(4)),
        }
    }
}

impl PasswordChecks {
    pub(crate) fn record_attempt(
        &self,
        source: IpAddr,
        username_key: &str,
    ) -> Result<(), AuthFailure> {
        self.attempts
            .lock()
            .map_err(|_| AuthFailure::Unavailable)?
            .record(source, username_key)
            .map_err(AuthFailure::RateLimited)
    }

    pub(crate) fn reserve_password_check(&self) -> Result<OwnedSemaphorePermit, AuthFailure> {
        self.checks
            .clone()
            .try_acquire_owned()
            .map_err(|_| AuthFailure::Unavailable)
    }
}

pub(super) async fn router(
    database: SqlitePool,
    grant: Arc<OfflineGrant>,
    password_checks: Arc<PasswordChecks>,
) -> io::Result<Router> {
    let refresh_cipher = grant.receipt_cipher(b"meowwave/refresh-receipt/v1")?;
    let invite_cipher = grant.receipt_cipher(b"meowwave/invite-receipt/v1")?;
    let device_cursor = grant.receipt_cipher(b"meowwave/device-cursor/v1")?;
    let pairing_cipher = grant.receipt_cipher(b"meowwave/account-pairing/v1")?;
    let dummy_hash = tokio::task::spawn_blocking(|| {
        Argon2::default()
            .hash_password(b"unused login timing placeholder")
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| io::Error::other("could not initialize password verification"))?
    .map_err(|_| io::Error::other("could not initialize password verification"))?;

    Ok(Router::new()
        .route("/v1/server/info", get(server_info::info))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/refresh", post(refresh))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/password", post(change_password))
        .route("/v1/me", get(current_user))
        .route("/v1/me/username", post(change_username))
        .route("/v1/me/devices", get(list_devices))
        .route(
            "/v1/me/desktop-enrollment",
            get(desktop_trust::status).post(desktop_trust::enroll),
        )
        .route("/v1/me/devices/{device_id}", delete(revoke_device))
        .route("/v1/admin/invites", post(create_invite))
        .merge(pairing::routes())
        .with_state(Arc::new(AuthState {
            database,
            grant,
            refresh_cipher,
            invite_cipher,
            device_cursor,
            pairing_cipher,
            pairing_limits: Mutex::new(PairingLimits::default()),
            password_checks,
            dummy_hash: dummy_hash.into(),
        })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
    device: Device,
    desktop_proof: Option<String>,
    desktop_enrollment: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Device {
    pub(super) id: Uuid,
    name: String,
    platform: Platform,
    installation_id: Option<Uuid>,
    origin: Option<String>,
}

impl Device {
    pub(super) fn is_windows(&self) -> bool {
        matches!(self.platform, Platform::Windows)
    }

    pub(super) fn paired_android(id: Uuid, name: String) -> Self {
        Self {
            id,
            name,
            platform: Platform::Android,
            installation_id: None,
            origin: None,
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        (1..=128).contains(&self.name.chars().count())
            && !self.name.trim().is_empty()
            && !self.name.chars().any(char::is_control)
            && match (&self.installation_id, &self.origin) {
                (None, None) => true,
                (Some(installation), None) => !self.is_windows() && !installation.is_nil(),
                (Some(_), Some(origin)) => {
                    (1..=2048).contains(&origin.len()) && !origin.chars().any(char::is_control)
                }
                _ => false,
            }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Platform {
    Windows,
    Android,
}

impl Platform {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Android => "android",
        }
    }
}

#[derive(sqlx::FromRow)]
struct Account {
    #[sqlx(flatten)]
    user: User,
    password_hash: String,
}

async fn login(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    input: Result<Json<Login>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let (_, username_key) = normalize_username(&input.username).ok_or(AuthFailure::Validation)?;
    let password = Zeroizing::new(input.password);
    if !valid_password(&password) || !input.device.is_valid() {
        return Err(AuthFailure::Validation);
    }
    state
        .password_checks
        .record_attempt(source, &username_key)?;

    let account: Option<Account> = sqlx::query_as(
        "SELECT id, username, password_hash, role, status, version FROM users WHERE username_key = ?",
    )
    .bind(&username_key)
    .fetch_optional(&state.database)
    .await?;
    let hash: Arc<str> = match &account {
        Some(account) => Arc::from(account.password_hash.as_str()),
        None => state.dummy_hash.clone(),
    };
    let permit = state.password_checks.reserve_password_check()?;
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?;
    let account = account
        .filter(|account| verified && account.user.status != "blocked")
        .ok_or(AuthFailure::Credentials)?;
    let proof = input.desktop_proof.map(Zeroizing::new);
    let enrollment = input.desktop_enrollment.map(Zeroizing::new);
    start_session(
        &state,
        &account,
        input.device,
        &username_key,
        proof.as_deref().map(String::as_str),
        enrollment.as_deref().map(String::as_str),
    )
    .await
}

async fn start_session(
    state: &AuthState,
    account: &Account,
    mut device: Device,
    username_key: &str,
    proof: Option<&str>,
    enrollment: Option<&str>,
) -> Result<Response, AuthFailure> {
    let user = &account.user;
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND password_hash = ? AND version = ? AND status = ? AND role = ?)",
    )
    .bind(&user.id)
    .bind(&account.password_hash)
    .bind(user.version)
    .bind(&user.status)
    .bind(&user.role)
    .fetch_one(&mut *transaction)
    .await?;
    if !current {
        return Err(AuthFailure::Credentials);
    }

    device
        .resolve_identity(&mut transaction, user, username_key)
        .await?;
    let grant =
        desktop_trust::login_grant(&mut transaction, user, &device, proof, enrollment, now).await?;
    let device_id = device.id;
    let mut issued = IssuedSession::initial(state, user, device_id, now)?;
    issued.set_desktop_authorized(grant.authorized());
    store_device_session(&mut transaction, user, device, now, &issued).await?;
    grant.save(&mut transaction, device_id, now).await?;
    transaction.commit().await?;
    Ok(issued.into_response())
}

pub(super) async fn store_device_session(
    connection: &mut SqliteConnection,
    user: &User,
    device: Device,
    now: i64,
    issued: &IssuedSession,
) -> Result<(), AuthFailure> {
    let device_id = device.id.to_string();
    let device_result = sqlx::query(
        "INSERT INTO devices (id, user_id, name, platform, last_seen) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, last_seen = excluded.last_seen
         WHERE devices.user_id = excluded.user_id AND devices.platform = excluded.platform AND devices.revoked_at IS NULL",
    )
    .bind(&device_id)
    .bind(&user.id)
    .bind(device.name)
    .bind(device.platform.as_str())
    .bind(now)
    .execute(&mut *connection)
    .await?;
    if device_result.rows_affected() == 0 {
        return Err(AuthFailure::Forbidden);
    }

    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND device_id = ? AND revoked_at IS NULL")
        .bind(now)
        .bind(&user.id)
        .bind(&device_id)
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "INSERT INTO sessions (id, user_id, device_id, access_hash, refresh_hash, expires_at, access_expires_at, desktop_authorized)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(device_id)
    .bind(&issued.access_hash)
    .bind(&issued.refresh_hash)
    .bind(issued.refresh_expires_at)
    .bind(issued.access_expires_at)
    .bind(issued.desktop_authorized)
    .execute(connection)
    .await?;
    Ok(())
}

pub(super) struct IssuedSession {
    pub(super) access_hash: Vec<u8>,
    pub(super) refresh_hash: Vec<u8>,
    pub(super) access_expires_at: i64,
    refresh_expires_at: i64,
    pub(super) body: serde_json::Value,
    desktop_authorized: bool,
}

impl IssuedSession {
    pub(super) fn set_desktop_authorized(&mut self, authorized: bool) {
        self.desktop_authorized = authorized;
        self.body["desktop_authorized"] = json!(authorized);
    }

    pub(super) fn initial(
        state: &AuthState,
        user: &User,
        device_id: Uuid,
        now: i64,
    ) -> Result<Self, AuthFailure> {
        Self::new(state, user, device_id, now, now + REFRESH_TTL_MS)
    }

    pub(super) fn new(
        state: &AuthState,
        user: &User,
        device_id: Uuid,
        now: i64,
        refresh_expires_at: i64,
    ) -> Result<Self, AuthFailure> {
        let access_expires_at = (now + ACCESS_TTL_MS).min(refresh_expires_at);
        let access_token = fresh_token()?;
        let refresh_token = fresh_token()?;
        let body = json!({
            "access_token": &*access_token,
            "refresh_token": &*refresh_token,
            "expires_at": iso_time(access_expires_at)?,
            "refresh_expires_at": iso_time(refresh_expires_at)?,
            "user": user,
            "device_id": device_id,
            "desktop_authorized": false,
            "offline_grant": state.grant.issue(&user.id, device_id, now, user.status == "active"),
        });
        Ok(Self {
            access_hash: token_hash(&access_token),
            refresh_hash: token_hash(&refresh_token),
            access_expires_at,
            refresh_expires_at,
            body,
            desktop_authorized: false,
        })
    }
}

impl IntoResponse for IssuedSession {
    fn into_response(self) -> Response {
        ([(header::CACHE_CONTROL, "no-store")], Json(self.body)).into_response()
    }
}

pub(crate) fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub(crate) fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub(crate) fn local_peer(address: SocketAddr) -> Result<IpAddr, AuthFailure> {
    let ip = address.ip().to_canonical();
    ip.is_loopback().then_some(ip).ok_or(AuthFailure::Forbidden)
}

pub(crate) fn fresh_token() -> Result<Zeroizing<String>, AuthFailure> {
    let mut bytes = Zeroizing::new([0; 32]);
    getrandom::fill(&mut *bytes).map_err(|_| AuthFailure::Unavailable)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}

pub(crate) fn iso_time(milliseconds: i64) -> Result<String, AuthFailure> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(milliseconds) * 1_000_000)
        .map_err(|_| AuthFailure::Unavailable)?
        .format(&Rfc3339)
        .map_err(|_| AuthFailure::Unavailable)
}

mod device_identity;
mod failure;
pub(crate) use failure::AuthFailure;
