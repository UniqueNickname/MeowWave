use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex},
};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Argon2,
};
use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, DefaultBodyLimit, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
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
    admin, admin_backups, admin_delete, admin_jobs,
    devices::{list_devices, revoke_device},
    invites::create_invite,
    normalize_username, now_ms,
    offline_grant::OfflineGrant,
    password::change_password,
    preferences,
    refresh::refresh,
    registration::register,
    session::{current_user, logout},
    valid_password, User,
};
use crate::rate_limit::LoginAttempts;

const ACCESS_TTL_MS: i64 = 15 * 60 * 1000;
const REFRESH_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub(super) struct AuthState {
    pub(super) database: SqlitePool,
    pub(super) grant: OfflineGrant,
    pub(super) refresh_cipher: XChaCha20Poly1305,
    pub(super) invite_cipher: XChaCha20Poly1305,
    pub(super) device_cursor: XChaCha20Poly1305,
    pub(super) admin_users_cursor: XChaCha20Poly1305,
    pub(super) admin_devices_cursor: XChaCha20Poly1305,
    pub(super) admin_jobs_cursor: XChaCha20Poly1305,
    pub(super) admin_backups_cursor: XChaCha20Poly1305,
    pub(super) admin_receipt_cipher: XChaCha20Poly1305,
    attempts: Mutex<LoginAttempts>,
    checks: Arc<Semaphore>,
    dummy_hash: Arc<str>,
}

impl AuthState {
    pub(super) fn record_attempt(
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

    pub(super) fn reserve_password_check(&self) -> Result<OwnedSemaphorePermit, AuthFailure> {
        self.checks
            .clone()
            .try_acquire_owned()
            .map_err(|_| AuthFailure::Unavailable)
    }
}

pub async fn auth_router(database: SqlitePool, signing_key_path: &Path) -> io::Result<Router> {
    let grant = OfflineGrant::open(signing_key_path)?;
    let refresh_cipher = grant.receipt_cipher(b"meowwave/refresh-receipt/v1")?;
    let invite_cipher = grant.receipt_cipher(b"meowwave/invite-receipt/v1")?;
    let device_cursor = grant.receipt_cipher(b"meowwave/device-cursor/v1")?;
    let catalog_cursor = grant.receipt_cipher(b"meowwave/catalog-cursor/v1")?;
    let catalog = crate::catalog::router(database.clone(), catalog_cursor);
    let playlist_cursor = grant.receipt_cipher(b"meowwave/playlist-cursor/v1")?;
    let playlists = crate::playlists::router(database.clone(), playlist_cursor);
    let imports = crate::imports::router(database.clone());
    let collection_cursor = grant.receipt_cipher(b"meowwave/collection-cursor/v1")?;
    let collections = crate::collection::router(database.clone(), collection_cursor);
    let sync_cursor = grant.receipt_cipher(b"meowwave/sync-cursor/v1")?;
    let sync = crate::sync::router(database.clone(), sync_cursor);
    let recommendation_cursor = grant.receipt_cipher(b"meowwave/recommendation-cursor/v1")?;
    let recommendations = crate::recommendations::router(database.clone(), recommendation_cursor);
    let admin_users_cursor = grant.receipt_cipher(b"meowwave/admin-users-cursor/v1")?;
    let admin_devices_cursor = grant.receipt_cipher(b"meowwave/admin-devices-cursor/v1")?;
    let admin_jobs_cursor = grant.receipt_cipher(b"meowwave/admin-jobs-cursor/v1")?;
    let admin_backups_cursor = grant.receipt_cipher(b"meowwave/admin-backups-cursor/v1")?;
    let admin_receipt_cipher = grant.receipt_cipher(b"meowwave/admin-action-receipt/v1")?;
    let dummy_hash = tokio::task::spawn_blocking(|| {
        Argon2::default()
            .hash_password(b"unused login timing placeholder")
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| io::Error::other("could not initialize password verification"))?
    .map_err(|_| io::Error::other("could not initialize password verification"))?;

    Ok(Router::new()
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/refresh", post(refresh))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/password", post(change_password))
        .route("/v1/me", get(current_user))
        .route(
            "/v1/me/preferences",
            get(preferences::get).patch(preferences::patch),
        )
        .route("/v1/me/devices", get(list_devices))
        .route("/v1/me/devices/{device_id}", delete(revoke_device))
        .route("/v1/admin/invites", post(create_invite))
        .route("/v1/admin/status", get(admin::status))
        .route(
            "/v1/admin/users",
            get(admin::list_users).post(admin::create_user),
        )
        .route(
            "/v1/admin/users/{user_id}",
            patch(admin::update_user).delete(admin_delete::commit),
        )
        .route(
            "/v1/admin/users/{user_id}/delete-preview",
            post(admin_delete::preview),
        )
        .route(
            "/v1/admin/users/{user_id}/delete-validate",
            post(admin_delete::validate),
        )
        .route(
            "/v1/admin/users/{user_id}/password-reset",
            post(admin::reset_password),
        )
        .route(
            "/v1/admin/users/{user_id}/devices",
            get(admin::list_devices),
        )
        .route(
            "/v1/admin/users/{user_id}/devices/{device_id}",
            delete(admin::revoke_device),
        )
        .route(
            "/v1/admin/jobs",
            get(admin_jobs::list_jobs).post(admin_jobs::create_job),
        )
        .route("/v1/admin/jobs/{job_id}/retry", post(admin_jobs::retry_job))
        .route(
            "/v1/admin/schedule",
            get(admin_jobs::get_schedule).put(admin_jobs::update_schedule),
        )
        .route(
            "/v1/admin/backups",
            get(admin_backups::list_backups).post(admin_backups::create_backup),
        )
        .route(
            "/v1/admin/backups/{backup_id}/restore-plan",
            post(admin_backups::create_restore_plan),
        )
        .route(
            "/v1/admin/restore-plans/{plan_id}/commit",
            post(admin_backups::commit_restore),
        )
        .layer(DefaultBodyLimit::max(8192))
        .with_state(Arc::new(AuthState {
            database,
            grant,
            refresh_cipher,
            invite_cipher,
            device_cursor,
            admin_users_cursor,
            admin_devices_cursor,
            admin_jobs_cursor,
            admin_backups_cursor,
            admin_receipt_cipher,
            attempts: Mutex::default(),
            checks: Arc::new(Semaphore::new(4)),
            dummy_hash: dummy_hash.into(),
        }))
        .merge(catalog)
        .merge(collections)
        .merge(playlists)
        .merge(imports)
        .merge(recommendations)
        .merge(sync))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    username: String,
    password: String,
    device: Device,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Device {
    pub(super) id: Uuid,
    name: String,
    platform: Platform,
}

impl Device {
    pub(super) fn is_valid(&self) -> bool {
        (1..=128).contains(&self.name.chars().count())
            && !self.name.trim().is_empty()
            && !self.name.chars().any(char::is_control)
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

#[derive(Debug)]
pub(crate) enum AuthFailure {
    Validation,
    Credentials,
    Expired,
    Forbidden,
    AccountDeleted,
    DeletePlanNotFound,
    DeletePlanExpired,
    DeletePlanNotValidated,
    DeviceNotFound,
    TrackNotFound,
    ArtistNotFound,
    ReleaseNotFound,
    PlaylistNotFound,
    ImportPreviewNotFound,
    ImportAlreadyApplied,
    ImportPreviewExpired,
    RecommendationNotFound,
    RecommendationStreamNotFound,
    JobNotFound,
    BackupNotFound,
    RestorePlanNotFound,
    BackupNotRestorable,
    RestorePlanExpired,
    SnapshotNotFound,
    SnapshotTooLarge,
    EmbeddingModelNotFound,
    EmbeddingModelNotAdmitted,
    EmbeddingTrustConflict,
    Conflict,
    SyncConflict,
    CursorExpired,
    InviteAlreadyIssued,
    UsernameTaken,
    UserNotFound,
    LastAdminProtected,
    CredentialsIssued,
    RateLimited(u64),
    Unavailable,
}

impl From<sqlx::Error> for AuthFailure {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

impl IntoResponse for AuthFailure {
    fn into_response(self) -> Response {
        let (status, code, retry_after) = match self {
            Self::Validation => (StatusCode::BAD_REQUEST, "VALIDATION_FAILED", None),
            Self::Credentials => (StatusCode::UNAUTHORIZED, "AUTH_INVALID_CREDENTIALS", None),
            Self::Expired => (StatusCode::UNAUTHORIZED, "AUTH_SESSION_EXPIRED", None),
            Self::Forbidden => (StatusCode::FORBIDDEN, "AUTH_FORBIDDEN", None),
            Self::AccountDeleted => (StatusCode::UNAUTHORIZED, "ACCOUNT_DELETED", None),
            Self::DeletePlanNotFound => {
                (StatusCode::NOT_FOUND, "ACCOUNT_DELETE_PLAN_NOT_FOUND", None)
            }
            Self::DeletePlanExpired => (StatusCode::CONFLICT, "ACCOUNT_DELETE_PLAN_EXPIRED", None),
            Self::DeletePlanNotValidated => (
                StatusCode::CONFLICT,
                "ACCOUNT_DELETE_PLAN_NOT_VALIDATED",
                None,
            ),
            Self::DeviceNotFound => (StatusCode::NOT_FOUND, "DEVICE_NOT_FOUND", None),
            Self::TrackNotFound => (StatusCode::NOT_FOUND, "TRACK_NOT_FOUND", None),
            Self::ArtistNotFound => (StatusCode::NOT_FOUND, "ARTIST_NOT_FOUND", None),
            Self::ReleaseNotFound => (StatusCode::NOT_FOUND, "RELEASE_NOT_FOUND", None),
            Self::PlaylistNotFound => (StatusCode::NOT_FOUND, "PLAYLIST_NOT_FOUND", None),
            Self::ImportPreviewNotFound => {
                (StatusCode::NOT_FOUND, "IMPORT_PREVIEW_NOT_FOUND", None)
            }
            Self::ImportAlreadyApplied => (StatusCode::CONFLICT, "IMPORT_ALREADY_APPLIED", None),
            Self::ImportPreviewExpired => (StatusCode::CONFLICT, "IMPORT_PREVIEW_EXPIRED", None),
            Self::RecommendationNotFound => {
                (StatusCode::NOT_FOUND, "RECOMMENDATION_NOT_FOUND", None)
            }
            Self::RecommendationStreamNotFound => (
                StatusCode::NOT_FOUND,
                "RECOMMENDATION_STREAM_NOT_FOUND",
                None,
            ),
            Self::JobNotFound => (StatusCode::NOT_FOUND, "JOB_NOT_FOUND", None),
            Self::BackupNotFound => (StatusCode::NOT_FOUND, "BACKUP_NOT_FOUND", None),
            Self::RestorePlanNotFound => (StatusCode::NOT_FOUND, "RESTORE_PLAN_NOT_FOUND", None),
            Self::BackupNotRestorable => (StatusCode::CONFLICT, "BACKUP_NOT_RESTORABLE", None),
            Self::RestorePlanExpired => (StatusCode::CONFLICT, "RESTORE_PLAN_EXPIRED", None),
            Self::SnapshotNotFound => (StatusCode::NOT_FOUND, "SNAPSHOT_NOT_FOUND", None),
            Self::SnapshotTooLarge => (StatusCode::CONFLICT, "SNAPSHOT_TOO_LARGE", None),
            Self::EmbeddingModelNotFound => {
                (StatusCode::NOT_FOUND, "EMBEDDING_MODEL_NOT_FOUND", None)
            }
            Self::EmbeddingModelNotAdmitted => {
                (StatusCode::FORBIDDEN, "EMBEDDING_MODEL_NOT_ADMITTED", None)
            }
            Self::EmbeddingTrustConflict => {
                (StatusCode::CONFLICT, "EMBEDDING_TRUST_CONFLICT", None)
            }
            Self::Conflict => (StatusCode::CONFLICT, "IDEMPOTENCY_MISMATCH", None),
            Self::SyncConflict => (StatusCode::CONFLICT, "SYNC_CONFLICT", None),
            Self::CursorExpired => (StatusCode::GONE, "CURSOR_EXPIRED", None),
            Self::InviteAlreadyIssued => (StatusCode::CONFLICT, "AUTH_INVITE_ALREADY_ISSUED", None),
            Self::UsernameTaken => (StatusCode::CONFLICT, "AUTH_USERNAME_TAKEN", None),
            Self::UserNotFound => (StatusCode::NOT_FOUND, "USER_NOT_FOUND", None),
            Self::LastAdminProtected => (StatusCode::CONFLICT, "AUTH_LAST_ADMIN_PROTECTED", None),
            Self::CredentialsIssued => (
                StatusCode::CONFLICT,
                "AUTH_CREDENTIALS_ALREADY_ISSUED",
                None,
            ),
            Self::RateLimited(delay) => (
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMIT_EXCEEDED",
                Some(delay),
            ),
            Self::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "SERVICE_UNAVAILABLE",
                Some(1),
            ),
        };
        let request_id = Uuid::new_v4().to_string();
        if status.is_server_error() {
            eprintln!(
                "{}",
                json!({ "operation": "auth", "code": code, "request_id": request_id })
            );
        }
        let mut response = (
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "code": code,
                "request_id": request_id,
                "retryable": retry_after.is_some(),
            })),
        )
            .into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        if matches!(self, Self::Expired) {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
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
    state.record_attempt(source, &username_key)?;

    let account: Option<Account> = sqlx::query_as(
        "SELECT id, username, password_hash, role, status, version FROM users WHERE username_key = ?",
    )
    .bind(username_key)
    .fetch_optional(&state.database)
    .await?;
    let hash: Arc<str> = match &account {
        Some(account) => Arc::from(account.password_hash.as_str()),
        None => state.dummy_hash.clone(),
    };
    let permit = state.reserve_password_check()?;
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
    start_session(&state, &account, input.device).await
}

async fn start_session(
    state: &AuthState,
    account: &Account,
    device: Device,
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

    let issued = IssuedSession::initial(state, user, device.id, now)?;
    store_device_session(&mut transaction, user, device, now, &issued).await?;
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
        "INSERT INTO sessions (id, user_id, device_id, access_hash, refresh_hash, expires_at, access_expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&user.id)
    .bind(device_id)
    .bind(&issued.access_hash)
    .bind(&issued.refresh_hash)
    .bind(issued.refresh_expires_at)
    .bind(issued.access_expires_at)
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
}

impl IssuedSession {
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
            "offline_grant": state.grant.issue(&user.id, device_id, now, user.status == "active"),
        });
        Ok(Self {
            access_hash: token_hash(&access_token),
            refresh_hash: token_hash(&refresh_token),
            access_expires_at,
            refresh_expires_at,
            body,
        })
    }
}

impl IntoResponse for IssuedSession {
    fn into_response(self) -> Response {
        ([(header::CACHE_CONTROL, "no-store")], Json(self.body)).into_response()
    }
}

pub(super) fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub(super) fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

pub(crate) fn local_peer(address: SocketAddr) -> Result<IpAddr, AuthFailure> {
    let ip = address.ip().to_canonical();
    ip.is_loopback().then_some(ip).ok_or(AuthFailure::Forbidden)
}

pub(super) fn fresh_token() -> Result<Zeroizing<String>, AuthFailure> {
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
