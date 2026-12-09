use crate::auth::{iso_time, local_peer, require_active, seal, AuthFailure};
use crate::recommendations::models::PageQuery;
use crate::recommendations::pagination::decode_cursor;
use crate::recommendations::responses::page;
use crate::recommendations::Recommendations;
use axum::extract::rejection::QueryRejection;
use axum::extract::ConnectInfo;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::Response;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::json;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;

pub(crate) async fn list_radios(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("recommendation-radios/{}", account.user_id);
    let (before, before_id): (i64, String) =
        decode_cursor(&state.cursor, query.cursor.as_deref(), &context)?
            .unwrap_or((i64::MAX, String::new()));
    let mut rows: Vec<(String, String, String, i64, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id, updated_at, source FROM radio_stations
         WHERE user_id = ? AND (updated_at, id) < (?, ?)
         ORDER BY updated_at DESC, id DESC LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(before)
    .bind(&before_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let payload = json!([last.3, last.0]);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(
            |(id, seed_kind, seed_id, updated_at, source)| -> Result<Value, AuthFailure> {
                Ok(json!({
                    "id": id,
                    "seed_kind": seed_kind,
                    "seed_id": seed_id,
                    "source": source,
                    "updated_at": iso_time(updated_at)?,
                }))
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Ok(page(StatusCode::OK, items, next, has_more))
}
