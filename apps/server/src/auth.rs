use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{password_hash::PasswordHasher, Argon2};
use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use sqlx::{SqliteExecutor, SqlitePool};
use thiserror::Error;
use uuid::Uuid;
use zeroize::Zeroizing;

mod admin;
mod admin_backups;
mod admin_delete;
mod admin_delete_data;
mod admin_jobs;
mod devices;
mod invites;
mod login;
mod offline_grant;
mod password;
pub(crate) mod preferences;
mod refresh;
mod registration;
mod sealed_response;
mod session;
mod storage_admin;
mod storage_client_priority;
mod storage_complete;
mod storage_delete;
mod storage_fallback;
mod storage_inventory;
pub(crate) mod storage_lyrics;
mod storage_media;
mod storage_nodes;
mod storage_plan;
mod storage_queue;
mod storage_queue_admin;
mod storage_read;

pub use login::auth_router;

/// Production uses one catalog instance for HTTP requests and the daily scheduler.
pub async fn auth_router_with_scheduler(
    database: SqlitePool,
    signing_key_path: &std::path::Path,
    config: crate::config::ServerConfig,
) -> std::io::Result<(axum::Router, tokio::task::JoinHandle<()>)> {
    let (router, catalog) = login::build_router(database.clone(), signing_key_path, true).await?;
    let task = tokio::spawn(crate::scheduler::run_with_catalog(
        database, config, catalog,
    ));
    Ok((router, task))
}
pub(crate) use login::{iso_time, local_peer, AuthFailure};
pub(crate) use sealed_response::{open as open_sealed, seal};
pub(crate) use session::{idempotency_key, require_active, ActiveAccount};

#[derive(serde::Serialize, sqlx::FromRow)]
struct User {
    id: String,
    username: String,
    role: String,
    status: String,
    version: i64,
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

async fn create_preferences<'e>(
    database: impl SqliteExecutor<'e>,
    user_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO preferences (user_id, data, privacy, version) VALUES (?, '{}', '{}', 1)",
    )
    .bind(user_id)
    .execute(database)
    .await?;
    Ok(())
}

fn normalize_username(username: &str) -> Option<(String, String)> {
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

fn valid_password(password: &str) -> bool {
    (12..=128).contains(&password.chars().count())
}

pub(crate) fn now_ms() -> Option<i64> {
    let duration = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_millis()).ok()
}
