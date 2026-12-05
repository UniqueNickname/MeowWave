use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

use super::{idempotency_key, local_peer, login::AuthState, require_active, AuthFailure};

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum ExplicitPolicy {
    Allow,
    Hide,
}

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
pub(super) struct Patch {
    version: i64,
    #[serde(default, deserialize_with = "present")]
    timezone: Option<String>,
    #[serde(default, deserialize_with = "present")]
    explicit_policy: Option<ExplicitPolicy>,
    #[serde(default, deserialize_with = "present")]
    privacy: Option<Privacy>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    explicit_policy: Option<ExplicitPolicy>,
}

#[derive(Serialize)]
struct Preferences {
    version: i64,
    #[serde(flatten)]
    settings: Settings,
    privacy: Privacy,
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

pub(super) async fn get(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(auth): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = auth.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let preferences = load(&mut transaction, &account.user_id).await?;
    transaction.commit().await?;
    Ok(response(preferences))
}

pub(super) async fn patch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(auth): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<Patch>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = auth.database.begin_with("BEGIN IMMEDIATE").await?;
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

    let mut current = load(&mut transaction, &account.user_id).await?;
    if current.version != input.version {
        return Err(AuthFailure::SyncConflict);
    }
    let merged = Settings {
        timezone: input.timezone.or_else(|| current.settings.timezone.clone()),
        explicit_policy: input.explicit_policy.or(current.settings.explicit_policy),
    };
    if merged != current.settings {
        current.version = current
            .version
            .checked_add(1)
            .ok_or(AuthFailure::Unavailable)?;
        let data = serde_json::to_string(&merged).map_err(|_| AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO preferences (user_id, data, privacy, version)
             VALUES (?, ?, json_object('history_visibility', 'private'), ?)
             ON CONFLICT(user_id) DO UPDATE SET data = json_patch(data, excluded.data),
               privacy = json_patch(privacy, excluded.privacy), version = excluded.version",
        )
        .bind(&account.user_id)
        .bind(data)
        .bind(current.version)
        .execute(&mut *transaction)
        .await?;
        current.settings = merged;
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
