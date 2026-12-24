use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{password_hash::PasswordHasher, Argon2};
use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use sqlx::SqlitePool;

use crate::preferences::create_preferences;
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

mod desktop_trust;
mod devices;
mod invites;
mod login;
mod offline_grant;
mod pairing;
mod password;
mod refresh;
mod registration;
mod sealed_response;
pub(crate) mod server_info;
mod session;
mod username;

pub use crate::app::{auth_router, auth_router_with_scheduler};
pub use desktop_trust::issue_desktop_enrollment;
pub(crate) use login::{
    fresh_token, iso_time, local_peer, token_hash, valid_token, AuthFailure, PasswordChecks,
};
pub(crate) use offline_grant::OfflineGrant;
pub(crate) use sealed_response::{open as open_sealed, seal};
pub(crate) use session::{
    authenticate, deleted_credential_fingerprint, idempotency_key, require_active, require_admin,
    ActiveAccount, Session,
};

pub(crate) async fn router(
    database: SqlitePool,
    grant: std::sync::Arc<OfflineGrant>,
    password_checks: std::sync::Arc<PasswordChecks>,
) -> std::io::Result<axum::Router> {
    login::router(database, grant, password_checks).await
}

#[derive(serde::Serialize, sqlx::FromRow)]
pub(crate) struct User {
    pub(crate) id: String,
    username: String,
    pub(crate) role: String,
    pub(crate) status: String,
    pub(crate) version: i64,
}

#[derive(Debug, Error)]
pub enum BootstrapError {
    #[error(
        "Username must contain 1 to 128 characters without control characters or outer whitespace"
    )]
    InvalidUsername,
    #[error("Password must contain 12 to 128 characters")]
    InvalidPassword,
    #[error("Initial administrator setup is only available before the first account is created")]
    AlreadyInitialized,
    #[error("Could not hash the password")]
    PasswordHash,
    #[error("Could not read the system clock")]
    Clock,
    #[error("Could not save the administrator and audit entry")]
    Storage,
}

pub async fn bootstrap_admin(
    database: &SqlitePool,
    username: &str,
    password: &str,
) -> Result<(), BootstrapError> {
    let (username, username_key) =
        normalize_username(username).ok_or(BootstrapError::InvalidUsername)?;
    if !valid_password(password) {
        return Err(BootstrapError::InvalidPassword);
    }

    let password = Zeroizing::new(password.to_owned());
    let password_hash = tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| BootstrapError::PasswordHash)?
    .map_err(|_| BootstrapError::PasswordHash)?;
    let now = now_ms().ok_or(BootstrapError::Clock)?;

    let id = Uuid::new_v4().to_string();
    let mut transaction = database
        .begin()
        .await
        .map_err(|_| BootstrapError::Storage)?;
    let result = sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?1, ?2, ?3, ?4, 'admin', 'active', 1, ?5, ?5
         WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(&id)
    .bind(username)
    .bind(username_key)
    .bind(password_hash)
    .bind(now)
    .execute(&mut *transaction)
    .await
    .map_err(|_| BootstrapError::Storage)?;
    if result.rows_affected() == 0 {
        return Err(BootstrapError::AlreadyInitialized);
    }

    create_preferences(&mut *transaction, &id)
        .await
        .map_err(|_| BootstrapError::Storage)?;
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?1, ?2, 'bootstrap_admin', 'user', ?2, ?3, 'success', ?4)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&id)
    .bind(Uuid::new_v4().to_string())
    .bind(now)
    .execute(&mut *transaction)
    .await
    .map_err(|_| BootstrapError::Storage)?;
    transaction
        .commit()
        .await
        .map_err(|_| BootstrapError::Storage)
}

pub(crate) fn normalize_username(username: &str) -> Option<(String, String)> {
    if !(1..=128).contains(&username.chars().count())
        || username.trim() != username
        || username.chars().any(char::is_control)
    {
        return None;
    }

    let normalizer = ComposingNormalizer::new_nfc();
    let username = normalizer.normalize(username);
    let folded = CaseMapper::new().fold_string(&username);
    let key = normalizer.normalize(&folded).into_owned();
    Some((username.into_owned(), key))
}

pub(crate) fn valid_password(password: &str) -> bool {
    (12..=128).contains(&password.chars().count())
}

pub(crate) fn now_ms() -> Option<i64> {
    let duration = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_millis()).ok()
}
