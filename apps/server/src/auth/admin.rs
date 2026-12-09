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
         WHERE action IN ('create', 'reset') AND sealed_response IS NOT NULL AND created_at <= ?",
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
        return Err(if matches!(action, "create" | "reset") {
            AuthFailure::CredentialsIssued
        } else {
            // A deleted target's receipt retains its digest but no personal response.
            AuthFailure::Conflict
        });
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

pub(super) async fn create_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<NewAccount>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let (username, username_key) =
        normalize_username(&input.username).ok_or(AuthFailure::Validation)?;
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of("create", "", &body)?;

    // Gate expensive hashing behind the authenticated role check, then repeat
    // the check inside the write transaction as the authoritative one.
    require_admin(&state.database, &headers).await?;
    let temporary = fresh_token()?;
    let password_hash = hash_password(&state, &temporary).await?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "create",
        "",
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }

    let user: Option<User> = sqlx::query_as(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'must_change_password', 1, ?6, ?6)
         ON CONFLICT(username_key) DO NOTHING
         RETURNING id, username, role, status, version",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(username)
    .bind(username_key)
    .bind(&password_hash)
    .bind(input.role.as_str())
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?;
    let user = user.ok_or(AuthFailure::UsernameTaken)?;
    create_preferences(&mut *transaction, &user.id)
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let response = json!({ "user": user, "temporary_password": &*temporary });
    save_receipt(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "create",
        &user.id,
        &digest,
        &response,
        StatusCode::CREATED,
        now,
    )
    .await?;
    audit(
        &mut transaction,
        &actor,
        "create_user",
        "user",
        &user.id,
        &request_id,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::CREATED, Some(response)))
}

pub(super) async fn update_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<AccountUpdate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of("update", &user_id, &body)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "update",
        &user_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }

    let current: Option<User> = load_user(&mut *transaction, &user_id).await?;
    let current = current.ok_or(AuthFailure::UserNotFound)?;
    if input.version != current.version {
        return Err(AuthFailure::SyncConflict);
    }
    if matches!(input.status, Some(AccountStatus::Active))
        && current.status == "must_change_password"
    {
        // Only the owner's password change lifts the forced-rotation status.
        return Err(AuthFailure::Validation);
    }
    let new_role = input
        .role
        .map_or_else(|| current.role.clone(), |role| role.as_str().to_owned());
    let new_status = input.status.map_or_else(
        || current.status.clone(),
        |status| status.as_str().to_owned(),
    );

    if current.role == "admin"
        && current.status == "active"
        && (new_role != "admin" || new_status != "active")
    {
        let other: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin' AND status = 'active' AND id != ?)",
        )
        .bind(&user_id)
        .fetch_one(&mut *transaction)
        .await?;
        if !other {
            return Err(AuthFailure::LastAdminProtected);
        }
    }

    let user = if new_role == current.role && new_status == current.status {
        current
    } else {
        let updated = sqlx::query(
            "UPDATE users SET role = ?1, status = ?2, version = version + 1, updated_at = ?3
             WHERE id = ?4 AND version = ?5",
        )
        .bind(new_role)
        .bind(&new_status)
        .bind(now)
        .bind(&user_id)
        .bind(input.version)
        .execute(&mut *transaction)
        .await?;
        // A concurrent change moved the row between the read and the write.
        if updated.rows_affected() == 0 {
            return Err(AuthFailure::SyncConflict);
        }
        if new_status == "blocked" {
            sqlx::query(
                "UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(&user_id)
            .execute(&mut *transaction)
            .await?;
        }
        audit(
            &mut transaction,
            &actor,
            "update_user",
            "user",
            &user_id,
            &request_id,
            now,
        )
        .await?;
        load_user(&mut *transaction, &user_id)
            .await?
            .ok_or(AuthFailure::UserNotFound)?
    };
    save_receipt(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "update",
        &user_id,
        &digest,
        &json!(user),
        StatusCode::OK,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!(user))))
}

pub(super) async fn reset_password(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let body = Value::Null;
    let digest = digest_of("reset", &user_id, &body)?;

    require_admin(&state.database, &headers).await?;
    // A blocked account stays blocked: reset only replaces the secret and
    // revokes the sessions, so check existence but not the status here.
    if load_user(&state.database, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let temporary = fresh_token()?;
    let password_hash = hash_password(&state, &temporary).await?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "reset",
        &user_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }
    load_user(&mut *transaction, &user_id)
        .await?
        .ok_or(AuthFailure::UserNotFound)?;

    sqlx::query(
        "UPDATE users SET password_hash = ?1,
                status = CASE WHEN status = 'blocked' THEN 'blocked' ELSE 'must_change_password' END,
                version = version + 1, updated_at = ?2
         WHERE id = ?3",
    )
    .bind(&password_hash)
    .bind(now)
    .bind(&user_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL")
        .bind(now)
        .bind(&user_id)
        .execute(&mut *transaction)
        .await?;
    let user = load_user(&mut *transaction, &user_id)
        .await?
        .ok_or(AuthFailure::UserNotFound)?;
    let response = json!({ "user": user, "temporary_password": &*temporary });
    save_receipt(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "reset",
        &user_id,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    audit(
        &mut transaction,
        &actor,
        "reset_password",
        "user",
        &user_id,
        &request_id,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

pub(super) async fn list_devices(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let (limit, cursor) = parse_page(query)?;
    let user_id = user_id.to_string();
    let mut transaction = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *transaction, &headers).await?;
    if load_user(&mut *transaction, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let context = actor.as_bytes();
    let after = match decode_cursor(&state.admin_devices_cursor, cursor, context).await? {
        Value::Null => String::new(),
        Value::String(id) => id,
        _ => return Err(AuthFailure::Validation),
    };
    let mut rows: Vec<DeviceRow> = sqlx::query_as(
        "SELECT id, name, platform, last_seen, revoked_at
         FROM devices WHERE user_id = ? AND id > ? ORDER BY id LIMIT ?",
    )
    .bind(&user_id)
    .bind(after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.admin_devices_cursor,
            &Value::String(last.id.clone()),
            context,
        )?))
    } else {
        None
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let mut device = json!({
                "id": row.id,
                "name": row.name,
                "platform": row.platform,
                "last_seen_at": iso_time(row.last_seen)?,
            });
            if let Some(revoked_at) = row.revoked_at {
                device["revoked_at"] = Value::String(iso_time(revoked_at)?);
            }
            Ok(device)
        })
        .collect::<Result<_, AuthFailure>>()?;
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(respond(StatusCode::OK, Some(body)))
}

pub(super) async fn revoke_device(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path((user_id, device_id)) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let device_id = device_id.to_string();
    let body = Value::Null;
    let digest = digest_of("revoke_device", &device_id, &body)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "revoke_device",
        &device_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }
    if load_user(&mut *transaction, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let revoked: Option<Option<i64>> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE user_id = ? AND id = ?")
            .bind(&user_id)
            .bind(&device_id)
            .fetch_optional(&mut *transaction)
            .await?;
    if revoked.ok_or(AuthFailure::DeviceNotFound)?.is_none() {
        sqlx::query("UPDATE devices SET revoked_at = ? WHERE user_id = ? AND id = ?")
            .bind(now)
            .bind(&user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND device_id = ? AND revoked_at IS NULL")
            .bind(now)
            .bind(&user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        audit(
            &mut transaction,
            &actor,
            "revoke_device",
            "device",
            &device_id,
            &request_id,
            now,
        )
        .await?;
    }
    save_receipt(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "revoke_device",
        &device_id,
        &digest,
        &Value::Null,
        StatusCode::NO_CONTENT,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}
