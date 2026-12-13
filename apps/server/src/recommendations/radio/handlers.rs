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

#[derive(sqlx::FromRow)]
struct StationRow {
    id: String,
    seed_kind: String,
    seed_id: String,
    updated_at: i64,
    source: String,
    title: Option<String>,
    artwork_url: Option<String>,
}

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
    let mut rows: Vec<StationRow> = sqlx::query_as(
        "SELECT s.id, s.seed_kind, s.seed_id, s.updated_at, s.source,
                CASE s.seed_kind
                  WHEN 'artist' THEN (SELECT name FROM artists WHERE id = s.seed_id)
                  ELSE (SELECT title FROM recordings WHERE id = s.seed_id)
                END AS title,
                CASE s.seed_kind
                  WHEN 'artist' THEN (SELECT artwork FROM discovery_artist_identities
                                      WHERE artist_id = s.seed_id)
                  ELSE (SELECT json_extract(value, '$.artwork_url') FROM metadata_evidence
                        WHERE entity_id = s.seed_id AND kind = 'recording'
                          AND field = 'metadata' AND origin = 'deezer'
                        ORDER BY observed_at DESC LIMIT 1)
                END AS artwork_url
         FROM radio_stations s
         WHERE s.user_id = ? AND (updated_at, id) < (?, ?)
           AND NOT EXISTS (SELECT 1 FROM disliked_artists d
             WHERE d.user_id = s.user_id AND s.seed_kind = 'artist' AND d.artist_id = s.seed_id)
           AND NOT EXISTS (SELECT 1 FROM recommendation_disliked_recordings d
             WHERE d.user_id = s.user_id AND s.seed_kind = 'recording' AND d.recording_id = s.seed_id)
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
        let payload = json!([last.updated_at, last.id]);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(|station| -> Result<Value, AuthFailure> {
            let mut row = json!({
                "id": station.id,
                "seed_kind": station.seed_kind,
                "seed_id": station.seed_id,
                "source": station.source,
                "updated_at": iso_time(station.updated_at)?,
            });
            if let Some(title) = station.title {
                row["title"] = json!(title);
            }
            if let Some(artwork) = station.artwork_url {
                row["artwork_url"] = json!(artwork);
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(page(StatusCode::OK, items, next, has_more))
}
