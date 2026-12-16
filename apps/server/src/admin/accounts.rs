use std::{net::SocketAddr, sync::Arc};

use argon2::{password_hash::PasswordHasher, Argon2};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqliteExecutor;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::AdminState;
use crate::auth::{
    fresh_token, idempotency_key, iso_time, local_peer, normalize_username, now_ms, require_admin,
    seal, AuthFailure, User,
};
use crate::operations::{audit, decode_cursor, digest_of, replay_guard, respond, save_receipt};
use crate::preferences::create_preferences;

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

async fn hash_password(
    state: &AdminState,
    password: &Zeroizing<String>,
) -> Result<String, AuthFailure> {
    let permit = state.password_checks.reserve_password_check()?;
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
    State(state): State<Arc<AdminState>>,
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
    State(state): State<Arc<AdminState>>,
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

mod mutations;
pub(super) use mutations::{create_user, reset_password, update_user};

mod devices;
pub(super) use devices::{list_devices, revoke_device};
