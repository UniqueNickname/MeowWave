use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    login::{iso_time, local_peer, AuthFailure, AuthState},
    now_ms,
    sealed_response::{open, seal},
    session::authenticate,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DeviceQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(sqlx::FromRow)]
struct DeviceRow {
    id: String,
    name: String,
    platform: String,
    last_seen: i64,
    revoked_at: Option<i64>,
}

#[derive(Serialize)]
struct Device {
    id: String,
    name: String,
    platform: String,
    last_seen_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revoked_at: Option<String>,
}

pub(super) async fn list_devices(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    query: Result<Query<DeviceQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }

    let mut transaction = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *transaction, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let context = session.user.id.as_bytes();
    let after = match query.cursor {
        None => String::new(),
        Some(cursor) if cursor.len() <= 4096 => {
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            let value =
                open(&state.device_cursor, &bytes, context).map_err(|_| AuthFailure::Validation)?;
            let id: Uuid = serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?;
            id.to_string()
        }
        Some(_) => return Err(AuthFailure::Validation),
    };

    let mut rows: Vec<DeviceRow> = sqlx::query_as(
        "SELECT id, name, platform, last_seen, revoked_at
         FROM devices WHERE user_id = ? AND id > ? ORDER BY id LIMIT ?",
    )
    .bind(&session.user.id)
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
            &state.device_cursor,
            &Value::String(last.id.clone()),
            context,
        )?))
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(|row| {
            Ok(Device {
                id: row.id,
                name: row.name,
                platform: row.platform,
                last_seen_at: iso_time(row.last_seen)?,
                revoked_at: row.revoked_at.map(iso_time).transpose()?,
            })
        })
        .collect::<Result<Vec<_>, AuthFailure>>()?;
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

pub(super) async fn revoke_device(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(device_id) = path.map_err(|_| AuthFailure::Validation)?;
    let device_id = device_id.to_string();
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *transaction, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    let user_id = &session.user.id;
    let revoked: Option<Option<i64>> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE user_id = ? AND id = ?")
            .bind(user_id)
            .bind(&device_id)
            .fetch_optional(&mut *transaction)
            .await?;
    if revoked.ok_or(AuthFailure::DeviceNotFound)?.is_none() {
        sqlx::query("UPDATE devices SET revoked_at = ? WHERE user_id = ? AND id = ?")
            .bind(now)
            .bind(user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND device_id = ? AND revoked_at IS NULL")
            .bind(now)
            .bind(user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO audit_log (id, actor_id, action, target_kind, target_id, request_id, outcome, created_at)
             VALUES (?, ?, 'revoke_device', 'device', ?, ?, 'success', ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(user_id)
        .bind(&device_id)
        .bind(Uuid::new_v4().to_string())
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}
