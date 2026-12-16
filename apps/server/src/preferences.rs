use std::net::SocketAddr;

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqliteExecutor, SqlitePool};

use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum HistoryVisibility {
    Private,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Privacy {
    history_visibility: HistoryVisibility,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Patch {
    version: i64,
    #[serde(default, deserialize_with = "present")]
    timezone: Option<String>,
    #[serde(default, deserialize_with = "present")]
    privacy: Option<Privacy>,
}

impl Patch {
    pub(crate) fn for_sync(
        base_version: Option<i64>,
        mut payload: Map<String, Value>,
    ) -> Result<Self, AuthFailure> {
        let version = base_version.unwrap_or(1);
        if version < 0
            || payload
                .insert("version".into(), Value::from(version))
                .is_some()
        {
            return Err(AuthFailure::Validation);
        }
        serde_json::from_value(Value::Object(payload)).map_err(|_| AuthFailure::Validation)
    }
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(PartialEq, Deserialize, Serialize)]
struct Settings {
    #[serde(skip_serializing_if = "Option::is_none")]
    timezone: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Preferences {
    pub(crate) version: i64,
    #[serde(flatten)]
    settings: Settings,
    privacy: Privacy,
}

pub(crate) enum Outcome {
    Applied,
    Duplicate,
    Conflict,
}

async fn load(database: &mut SqliteConnection, user: &str) -> Result<Preferences, AuthFailure> {
    let (version, data): (i64, String) = sqlx::query_as(
        "SELECT coalesce(p.version, 1), coalesce(p.data, '{}')
         FROM users u LEFT JOIN preferences p ON p.user_id = u.id WHERE u.id = ?",
    )
    .bind(user)
    .fetch_one(database)
    .await?;
    Ok(Preferences {
        version,
        settings: serde_json::from_str(&data).map_err(|_| AuthFailure::Unavailable)?,
        privacy: Privacy {
            history_visibility: HistoryVisibility::Private,
        },
    })
}

fn response(body: impl Serialize) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn get(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(database): State<SqlitePool>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let preferences = load(&mut transaction, &account.user_id).await?;
    transaction.commit().await?;
    Ok(response(preferences))
}

async fn patch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(database): State<SqlitePool>,
    headers: HeaderMap,
    input: Result<Json<Patch>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM preference_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&key)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let body: Value = serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(response(body));
    }

    let (current, outcome) = apply(&mut transaction, &account.user_id, input).await?;
    if matches!(outcome, Outcome::Conflict) {
        return Err(AuthFailure::SyncConflict);
    }
    let body = serde_json::to_string(&current).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO preference_receipts (user_id, device_id, request_id, digest, response)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(key)
    .bind(digest.as_slice())
    .bind(body)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(response(current))
}

pub(crate) async fn apply(
    database: &mut SqliteConnection,
    user: &str,
    input: Patch,
) -> Result<(Preferences, Outcome), AuthFailure> {
    let mut current = load(database, user).await?;
    if current.version != input.version {
        return Ok((current, Outcome::Conflict));
    }
    let merged = Settings {
        timezone: input.timezone.or_else(|| current.settings.timezone.clone()),
    };
    if merged == current.settings {
        return Ok((current, Outcome::Duplicate));
    }
    current.version = current
        .version
        .checked_add(1)
        .ok_or(AuthFailure::Unavailable)?;
    current.settings = merged;
    let data = serde_json::to_string(&current.settings).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO preferences (user_id, data, privacy, version)
         VALUES (?, ?, json_object('history_visibility', 'private'), ?)
         ON CONFLICT(user_id) DO UPDATE SET data = json_patch(data, excluded.data),
           privacy = json_patch(privacy, excluded.privacy), version = excluded.version",
    )
    .bind(user)
    .bind(data)
    .bind(current.version)
    .execute(&mut *database)
    .await?;
    let body = serde_json::to_string(&current).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?1, 'personal', 'preferences', ?1, ?2, ?3, 'upsert', ?4)",
    )
    .bind(user)
    .bind(current.version)
    .bind(body)
    .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
    .execute(database)
    .await?;
    Ok((current, Outcome::Applied))
}
pub(crate) async fn create_preferences<'e>(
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

pub(crate) fn router(database: SqlitePool) -> axum::Router {
    axum::Router::new()
        .route("/v1/me/preferences", axum::routing::get(get).patch(patch))
        .with_state(database)
}
