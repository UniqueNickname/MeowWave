use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::QueryRejection, ConnectInfo, Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::SqlitePool;

use crate::auth::{local_peer, open_sealed, require_active, seal, AuthFailure};

struct SyncState {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route("/v1/sync/pull", get(pull))
        .with_state(Arc::new(SyncState { database, cursor }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PullQuery {
    cursor: Option<String>,
    limit: Option<u16>,
}

#[derive(Deserialize, Serialize)]
struct Cursor {
    epoch: String,
    after: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Change {
    seq: i64,
    scope: String,
    kind: String,
    entity_id: String,
    version: i64,
    action: String,
    #[sqlx(try_from = "Option<String>")]
    #[serde(skip_serializing_if = "Payload::is_absent")]
    payload: Payload,
}

#[derive(Serialize)]
#[serde(transparent)]
struct Payload(Option<Map<String, Value>>);

impl Payload {
    fn is_absent(&self) -> bool {
        self.0.is_none()
    }
}

impl TryFrom<Option<String>> for Payload {
    type Error = serde_json::Error;

    fn try_from(raw: Option<String>) -> Result<Self, Self::Error> {
        raw.as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map(Self)
    }
}

#[derive(Serialize)]
struct Page {
    items: Vec<Change>,
    next_cursor: String,
    has_more: bool,
}

async fn pull(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<PullQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit)
        || query
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.len() > 4096)
    {
        return Err(AuthFailure::Validation);
    }

    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = account.user_id.as_bytes();
    let (epoch, retained_through, head): (String, i64, i64) = sqlx::query_as(
        "SELECT epoch, retained_through,
                max(retained_through, coalesce((SELECT max(seq) FROM change_log), 0))
         FROM sync_state WHERE singleton = 1",
    )
    .fetch_one(&mut *transaction)
    .await?;
    let after = if let Some(cursor) = query.cursor {
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value =
            open_sealed(&sync.cursor, &bytes, context).map_err(|_| AuthFailure::Validation)?;
        let cursor: Cursor = serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?;
        if cursor.epoch != epoch {
            return Err(AuthFailure::CursorExpired);
        }
        cursor.after
    } else {
        0
    };
    if !(retained_through..=head).contains(&after) {
        return Err(AuthFailure::CursorExpired);
    }
    let mut items: Vec<Change> = sqlx::query_as(
        "SELECT seq, scope, kind, entity_key AS entity_id, version, operation AS action, payload
         FROM change_log WHERE audience_id IS NULL AND scope = 'catalog' AND seq > ?1
         UNION ALL
         SELECT seq, scope, kind, entity_key, version, operation, payload
         FROM change_log WHERE audience_id = ?2 AND scope = 'personal' AND seq > ?1
         ORDER BY seq LIMIT ?3",
    )
    .bind(after)
    .bind(&account.user_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = items.len() > usize::from(limit);
    items.truncate(usize::from(limit));
    // At the end of the visible log, also advance past changes for other accounts.
    let after = if has_more {
        items.last().ok_or(AuthFailure::Unavailable)?.seq
    } else {
        head
    };
    let cursor =
        serde_json::to_value(Cursor { epoch, after }).map_err(|_| AuthFailure::Unavailable)?;
    let next_cursor = URL_SAFE_NO_PAD.encode(seal(&sync.cursor, &cursor, context)?);
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Page {
            items,
            next_cursor,
            has_more,
        }),
    )
        .into_response())
}
