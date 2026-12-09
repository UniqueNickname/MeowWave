use std::{net::SocketAddr, sync::Arc};

use argon2::{password_hash::PasswordHasher, Argon2};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, SqliteExecutor, Transaction};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    create_preferences, idempotency_key,
    login::{fresh_token, iso_time, local_peer, AuthFailure, AuthState},
    normalize_username, now_ms,
    sealed_response::{open, seal},
    session::authenticate,
    User,
};

// Temporary credentials stay replayable by the same Idempotency-Key for a
// limited window; afterwards the sealed response is destroyed and the receipt
// only reports that the issuance already happened.
const CREDENTIAL_WINDOW_MS: i64 = 60_000;

#[derive(sqlx::FromRow)]
struct Receipt {
    digest: Vec<u8>,
    sealed_response: Option<Vec<u8>>,
    status_code: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(super) enum Role {
    User,
    Admin,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Admin => "admin",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct NewAccount {
    username: String,
    role: Role,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(super) enum AccountStatus {
    Active,
    Blocked,
}

impl AccountStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Blocked => "blocked",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AccountUpdate {
    status: Option<AccountStatus>,
    role: Option<Role>,
    version: i64,
}

#[derive(sqlx::FromRow)]
struct AccountRow {
    #[sqlx(flatten)]
    user: User,
    username_key: String,
}

#[derive(sqlx::FromRow)]
struct DeviceRow {
    id: String,
    name: String,
    platform: String,
    last_seen: i64,
    revoked_at: Option<i64>,
}

pub(super) async fn require_admin<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
) -> Result<(String, String), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(database, headers, now).await?;
    if session.user.role != "admin" || session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    Ok((session.user.id, session.device_id))
}

pub(super) fn digest_of(action: &str, target: &str, body: &Value) -> Result<Vec<u8>, AuthFailure> {
    let canonical = serde_json::to_vec(&json!(
        { "action": action, "target": target, "body": body }
    ))
    .map_err(|_| AuthFailure::Unavailable)?;
    Ok(Sha256::digest(canonical).to_vec())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn replay_guard(
    state: &AuthState,
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    device: &str,
    request_id: &str,
    action: &str,
    target: &str,
    body: &Value,
    now: i64,
) -> Result<Option<(StatusCode, Option<Value>)>, AuthFailure> {
    sqlx::query(
        "UPDATE admin_action_receipts SET sealed_response = NULL
         WHERE action IN ('create', 'reset', 'storage_pairing_create') AND sealed_response IS NOT NULL AND created_at <= ?",
    )
    .bind(now - CREDENTIAL_WINDOW_MS)
    .execute(&mut **transaction)
    .await?;
    let digest = digest_of(action, target, body)?;
    let receipt: Option<Receipt> = sqlx::query_as(
        "SELECT digest, sealed_response, status_code FROM admin_action_receipts
         WHERE actor_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(actor)
    .bind(device)
    .bind(request_id)
    .fetch_optional(&mut **transaction)
    .await?;
    let Some(receipt) = receipt else {
        return Ok(None);
    };
    if receipt.digest != digest {
        return Err(AuthFailure::Conflict);
    }
    let status = StatusCode::from_u16(
        u16::try_from(receipt.status_code).map_err(|_| AuthFailure::Unavailable)?,
    )
    .map_err(|_| AuthFailure::Unavailable)?;
    let Some(sealed) = receipt.sealed_response else {
        return Err(
            if matches!(action, "create" | "reset" | "storage_pairing_create") {
                AuthFailure::CredentialsIssued
            } else {
                // A deleted target's receipt retains its digest but no personal response.
                AuthFailure::Conflict
            },
        );
    };
    let context = format!("{actor}:{device}:{request_id}");
    let value = open(&state.admin_receipt_cipher, &sealed, context.as_bytes())?;
    Ok(Some((status, Some(value))))
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn save_receipt(
    state: &AuthState,
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    device: &str,
    request_id: &str,
    action: &str,
    target: &str,
    digest: &[u8],
    body: &Value,
    status: StatusCode,
    now: i64,
) -> Result<(), AuthFailure> {
    let context = format!("{actor}:{device}:{request_id}");
    let sealed = seal(&state.admin_receipt_cipher, body, context.as_bytes())?;
    sqlx::query(
        "INSERT INTO admin_action_receipts
         (actor_id, device_id, request_id, action, target_id, digest, sealed_response, status_code, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(actor)
    .bind(device)
    .bind(request_id)
    .bind(action)
    .bind(target)
    .bind(digest)
    .bind(sealed)
    .bind(i64::from(status.as_u16()))
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(super) async fn audit(
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    action: &str,
    target_kind: &str,
    target: &str,
    request_id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 'success', ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(actor)
    .bind(action)
    .bind(target_kind)
    .bind(target)
    .bind(request_id)
    .bind(now)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

pub(super) fn respond(status: StatusCode, body: Option<Value>) -> Response {
    match body {
        Some(body) => (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        None => (status, [(header::CACHE_CONTROL, "no-store")]).into_response(),
    }
}

pub(super) fn parse_page(
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<(u16, Option<String>), AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    Ok((limit, query.cursor))
}

pub(super) async fn decode_cursor(
    cipher: &XChaCha20Poly1305,
    cursor: Option<String>,
    context: &[u8],
) -> Result<Value, AuthFailure> {
    match cursor {
        None => Ok(Value::Null),
        Some(cursor) if cursor.len() <= 4096 => {
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            open(cipher, &bytes, context).map_err(|_| AuthFailure::Validation)
        }
        Some(_) => Err(AuthFailure::Validation),
    }
}

async fn hash_password(
    state: &AuthState,
    password: &Zeroizing<String>,
) -> Result<String, AuthFailure> {
    let permit = state.reserve_password_check()?;
    let password = Zeroizing::new(password.to_string());
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash| hash.to_string())
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?
    .map_err(|_| AuthFailure::Unavailable)
}

async fn load_user<'e>(
    database: impl SqliteExecutor<'e>,
    user_id: &str,
) -> Result<Option<User>, AuthFailure> {
    Ok(
        sqlx::query_as("SELECT id, username, role, status, version FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(database)
            .await?,
    )
}

pub(super) async fn status(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = state.database.begin().await?;
    require_admin(&mut *transaction, &headers).await?;
    let database_bytes: i64 = sqlx::query_scalar(
        "SELECT (SELECT * FROM pragma_page_count()) * (SELECT * FROM pragma_page_size())",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&mut *transaction)
        .await?;
    let jobs_running: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE status = 'running'")
            .fetch_one(&mut *transaction)
            .await?;
    let database_file: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_one(&mut *transaction)
            .await?;
    transaction.commit().await?;
    let disk_free_bytes =
        fs2::available_space(database_file).map_err(|_| AuthFailure::Unavailable)?;
    let body = json!({
        "database_bytes": database_bytes,
        "schema_version": schema_version,
        "jobs_running": jobs_running,
        "disk_free_bytes": i64::try_from(disk_free_bytes).map_err(|_| AuthFailure::Unavailable)?,
        "build_version": env!("CARGO_PKG_VERSION"),
    });
    Ok(respond(StatusCode::OK, Some(body)))
}

pub(super) async fn list_users(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let (limit, cursor) = parse_page(query)?;
    let mut transaction = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *transaction, &headers).await?;
    let context = actor.as_bytes();
    let (after_key, after_id) =
        match decode_cursor(&state.admin_users_cursor, cursor, context).await? {
            Value::Null => (String::new(), String::new()),
            Value::Array(pair) => match pair.as_slice() {
                [Value::String(key), Value::String(id)] => (key.clone(), id.clone()),
                _ => return Err(AuthFailure::Validation),
            },
            _ => return Err(AuthFailure::Validation),
        };
    let mut rows: Vec<AccountRow> = sqlx::query_as(
        "SELECT id, username, role, status, version, username_key FROM users
         WHERE username_key > ?1 OR (username_key = ?1 AND id > ?2)
         ORDER BY username_key, id LIMIT ?3",
    )
    .bind(&after_key)
    .bind(&after_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.admin_users_cursor,
            &json!([last.username_key.clone(), last.user.id.clone()]),
            context,
        )?))
    } else {
        None
    };
    let items: Vec<User> = rows.into_iter().map(|row| row.user).collect();
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(respond(StatusCode::OK, Some(body)))
}

mod accounts;
pub(super) use accounts::{create_user, reset_password, update_user};

mod devices;
pub(super) use devices::{list_devices, revoke_device};
