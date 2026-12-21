use std::{borrow::Cow, net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::QueryRejection, ConnectInfo, Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{SqliteConnection, SqlitePool};

use crate::auth::{local_peer, open_sealed, require_active, seal, AuthFailure};

mod availability;
mod listening;
mod push;
mod snapshots;
mod taste;

pub(crate) use listening::{backfill_listening_daily, backfill_playback_attempts};
pub(crate) use taste::poll_taste_refresh;
pub use taste::run_taste_refresh;
pub(crate) use taste::{
    collection_models as taste_collection_models, current_models as taste_cluster_models,
    CONFIG_VERSION as TASTE_CONFIG_VERSION,
};

struct SyncState {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route(
            "/v1/sync/push",
            post(push::push).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)),
        )
        .route("/v1/sync/pull", get(pull))
        .route("/v1/me/availability", get(availability::list))
        .route("/v1/me/listening/history", get(listening::list_history))
        .route("/v1/me/listening/stats", get(listening::list_stats))
        .route("/v1/me/listening/recent", get(listening::list_recent))
        .route("/v1/me/taste/profile", get(taste::get_profile))
        .route(
            "/v1/me/taste/less-like-this/{recording_id}",
            get(taste::get_less_like_this)
                .put(taste::record_less_like_this)
                .delete(taste::undo_less_like_this),
        )
        .route(
            "/v1/me/taste/less-like-this/discovery/{provider_id}",
            get(taste::get_discovery_feedback)
                .put(taste::record_discovery_feedback)
                .delete(taste::undo_discovery_feedback),
        )
        .route(
            "/v1/me/taste/disliked-artists/{artist_id}",
            get(taste::get_artist_feedback)
                .put(taste::set_artist_feedback)
                .delete(taste::remove_artist_feedback),
        )
        .route("/v1/sync/snapshots", post(snapshots::create))
        .route("/v1/sync/snapshots/{snapshot_id}", get(snapshots::page))
        .with_state(Arc::new(SyncState { database, cursor }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    cursor: Option<String>,
    limit: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PullQuery {
    cursor: Option<String>,
    limit: Option<u16>,
    #[serde(default)]
    include_likes: bool,
    #[serde(default)]
    include_availability: bool,
    #[serde(default)]
    include_preferences: bool,
    #[serde(default)]
    include_releases: bool,
}

impl PageQuery {
    fn limit(&self) -> Result<u16, AuthFailure> {
        page_limit(self.limit, self.cursor.as_deref())
    }
}

fn page_limit(limit: Option<u16>, cursor: Option<&str>) -> Result<u16, AuthFailure> {
    let limit = limit.unwrap_or(50);
    if !(1..=250).contains(&limit) || cursor.is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthFailure::Validation);
    }
    Ok(limit)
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
    let limit = page_limit(query.limit, query.cursor.as_deref())?;

    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = pull_context(
        &account.user_id,
        query.include_likes,
        query.include_availability,
    );
    let context = if query.include_preferences {
        Cow::Owned(format!("preferences/{context}"))
    } else {
        context
    };
    let context = release_context(context, query.include_releases);
    let (epoch, retained_through, head) = watermark(&mut transaction).await?;
    let after = if let Some(cursor) = query.cursor {
        let cursor: Cursor = sync.decode(&cursor, context.as_bytes())?;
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
           AND (?7 OR kind <> 'release')
         UNION ALL
         SELECT seq, scope, kind, entity_key, version, operation, payload
         FROM change_log WHERE audience_id = ?2 AND scope = 'personal' AND seq > ?1
           AND (?4 OR kind <> 'like') AND (?5 OR kind <> 'availability')
           AND (?6 OR kind <> 'preferences')
         ORDER BY seq LIMIT ?3",
    )
    .bind(after)
    .bind(&account.user_id)
    .bind(i64::from(limit) + 1)
    .bind(query.include_likes)
    .bind(query.include_availability)
    .bind(query.include_preferences)
    .bind(query.include_releases)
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
    let next_cursor = sync.encode(Cursor { epoch, after }, context.as_bytes())?;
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

fn pull_context(user: &str, include_likes: bool, include_availability: bool) -> Cow<'_, str> {
    match (include_likes, include_availability) {
        (true, true) => Cow::Owned(format!("likes/availability/{user}")),
        (false, true) => Cow::Owned(format!("availability/pull/{user}")),
        (true, false) => Cow::Owned(format!("likes/{user}")),
        (false, false) => Cow::Borrowed(user),
    }
}

fn release_context(context: Cow<'_, str>, include_releases: bool) -> Cow<'_, str> {
    if include_releases {
        Cow::Owned(format!("releases/{context}"))
    } else {
        context
    }
}

async fn watermark(database: &mut SqliteConnection) -> Result<(String, i64, i64), AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT epoch, retained_through,
                max(retained_through, coalesce((SELECT max(seq) FROM change_log), 0))
         FROM sync_state WHERE singleton = 1",
    )
    .fetch_one(database)
    .await?)
}

impl SyncState {
    fn encode(&self, cursor: impl Serialize, context: &[u8]) -> Result<String, AuthFailure> {
        let cursor = serde_json::to_value(cursor).map_err(|_| AuthFailure::Unavailable)?;
        Ok(URL_SAFE_NO_PAD.encode(seal(&self.cursor, &cursor, context)?))
    }

    fn decode<T: DeserializeOwned>(&self, cursor: &str, context: &[u8]) -> Result<T, AuthFailure> {
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value =
            open_sealed(&self.cursor, &bytes, context).map_err(|_| AuthFailure::Validation)?;
        serde_json::from_value(value).map_err(|_| AuthFailure::Validation)
    }
}
