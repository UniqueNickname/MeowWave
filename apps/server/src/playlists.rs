use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ConnectInfo, DefaultBodyLimit, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::auth::{
    idempotency_key, local_peer, now_ms, open_sealed, require_active, seal, ActiveAccount,
    AuthFailure,
};
mod items;
mod likes;
pub(crate) use items::{apply_item, ItemOperation};
pub(crate) use likes::{apply_like, snapshot_likes, LikeOutcome, LikeState, SetSaved};

pub(crate) const SELECT_PLAYLIST: &str = "
    SELECT p.id, p.title, p.description, p.revision,
           (SELECT count(*) FROM playlist_items i
            WHERE i.user_id = p.user_id AND i.playlist_id = p.id AND i.deleted_at IS NULL) AS item_count
    FROM playlists p WHERE p.deleted_at IS NULL AND p.user_id = ";

struct Library {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route("/v1/me/likes", get(likes::list))
        .route("/v1/me/likes/{recording_id}", put(likes::set))
        .route("/v1/me/playlists", get(list).post(create))
        .route("/v1/me/playlists/{playlist_id}", get(read))
        .route(
            "/v1/me/playlists/{playlist_id}/items",
            get(items::list).post(items::apply),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(Arc::new(Library { database, cursor }))
}

#[derive(Serialize, Deserialize, sqlx::FromRow)]
pub(crate) struct Playlist {
    pub(crate) id: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    pub(crate) revision: i64,
    item_count: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(Serialize)]
struct Page {
    items: Vec<Playlist>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = library.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = account.user_id.as_bytes();
    let mut after = String::new();
    if let Some(cursor) = query.cursor {
        if cursor.len() > 4096 {
            return Err(AuthFailure::Validation);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value =
            open_sealed(&library.cursor, &bytes, context).map_err(|_| AuthFailure::Validation)?;
        let id: Uuid = serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?;
        after = id.to_string();
    }
    let mut select = QueryBuilder::new(SELECT_PLAYLIST);
    select
        .push_bind(&account.user_id)
        .push(" AND p.id > ")
        .push_bind(after)
        .push(" ORDER BY p.id LIMIT ")
        .push_bind(i64::from(limit) + 1);
    let mut items = select
        .build_query_as::<Playlist>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;
    let has_more = items.len() > usize::from(limit);
    items.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let id = &items.last().ok_or(AuthFailure::Unavailable)?.id;
        Some(URL_SAFE_NO_PAD.encode(seal(&library.cursor, &serde_json::json!(id), context)?))
    } else {
        None
    };
    Ok(response(
        StatusCode::OK,
        Page {
            items,
            has_more,
            next_cursor,
        },
    ))
}

async fn read(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut transaction = library.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let playlist = get_playlist(&mut transaction, &account.user_id, &id.to_string())
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, playlist))
}

pub(crate) async fn get_playlist(
    database: &mut SqliteConnection,
    user: &str,
    id: &str,
) -> Result<Option<Playlist>, sqlx::Error> {
    let mut select = QueryBuilder::new(SELECT_PLAYLIST);
    select.push_bind(user).push(" AND p.id = ").push_bind(id);
    select
        .build_query_as::<Playlist>()
        .fetch_optional(database)
        .await
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistInput {
    pub(crate) id: Uuid,
    pub(crate) title: String,
    pub(crate) description: Option<String>,
}

impl PlaylistInput {
    pub(crate) fn validate(&self) -> Result<(), AuthFailure> {
        if self.title.trim().is_empty()
            || self.title.chars().count() > 200
            || self.title.chars().any(char::is_control)
            || self
                .description
                .as_ref()
                .is_some_and(|text| text.chars().count() > 2000)
        {
            return Err(AuthFailure::Validation);
        }
        Ok(())
    }
}

async fn create(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    input: Result<Json<PlaylistInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    input.validate()?;
    let mut transaction = library.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let (playlist, _) = apply_create(&mut transaction, &account, &request_id, input)
        .await
        .map_err(|error| match error {
            AuthFailure::SyncConflict => AuthFailure::Conflict,
            error => error,
        })?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, playlist))
}

pub(crate) async fn apply_create(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    request_id: &str,
    input: PlaylistInput,
) -> Result<(Playlist, bool), AuthFailure> {
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let id = input.id.to_string();
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM playlist_receipts WHERE user_id = ? AND device_id = ? AND request_id = ?",
    ).bind(&account.user_id).bind(&account.device_id).bind(request_id).fetch_optional(&mut *database).await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let playlist: Playlist =
            serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        return Ok((playlist, true));
    }

    let inserted = sqlx::query(
        "INSERT INTO playlists (id, user_id, title, description, revision) VALUES (?, ?, ?, ?, 1)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&id)
    .bind(&account.user_id)
    .bind(&input.title)
    .bind(&input.description)
    .execute(&mut *database)
    .await?
    .rows_affected()
        == 1;
    let playlist = get_playlist(database, &account.user_id, &id)
        .await?
        .filter(|playlist| {
            playlist.title == input.title
                && playlist.description == input.description
                && playlist.revision == 1
        })
        .ok_or(if inserted {
            AuthFailure::Unavailable
        } else {
            AuthFailure::SyncConflict
        })?;
    let body = serde_json::to_string(&playlist).map_err(|_| AuthFailure::Unavailable)?;
    if inserted {
        let now = now_ms().ok_or(AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
             VALUES (?, 'personal', 'playlist', ?, 1, ?, 'upsert', ?)",
        ).bind(&account.user_id).bind(&id).bind(&body).bind(now).execute(&mut *database).await?;
    }
    sqlx::query(
        "INSERT INTO playlist_receipts (user_id, device_id, request_id, playlist_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    ).bind(&account.user_id).bind(&account.device_id).bind(request_id).bind(id)
        .bind(digest.as_slice()).bind(body).execute(database).await?;
    Ok((playlist, !inserted))
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
