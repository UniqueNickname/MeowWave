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
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::auth::{
    idempotency_key, local_peer, now_ms, open_sealed, require_active, seal, ActiveAccount,
    AuthFailure,
};
mod items;
mod likes;
mod storage;
pub(crate) use items::{apply_item, ItemOperation};
pub(crate) use likes::{apply_like, snapshot_likes, LikeOutcome, LikeState, SetSaved};

pub(crate) const SELECT_PLAYLIST: &str = "
    SELECT p.id, p.title, p.description, p.revision, p.cover,
           nullif((SELECT json_group_array(recording_id) FROM (
               SELECT i.recording_id FROM playlist_items i
               JOIN playlist_item_additions a ON a.item_id = i.id
               WHERE i.user_id = p.user_id AND i.playlist_id = p.id AND i.deleted_at IS NULL
               GROUP BY i.recording_id ORDER BY min(a.added_order), i.recording_id LIMIT 50
           )), '[]') AS cover_tracks,
           (SELECT count(*) FROM playlist_items i
            WHERE i.user_id = p.user_id AND i.playlist_id = p.id AND i.deleted_at IS NULL) AS item_count
    FROM playlists p WHERE p.deleted_at IS NULL AND p.user_id = ";

struct Library {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route("/v1/me/storage/protection", get(storage::protection))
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
    #[serde(skip_serializing_if = "Option::is_none")]
    cover: Option<String>,
    #[sqlx(try_from = "Option<String>")]
    #[serde(default, skip_serializing_if = "CoverTracks::is_absent")]
    cover_tracks: CoverTracks,
    pub(crate) revision: i64,
    item_count: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
struct CoverTracks(Option<Vec<String>>);

impl CoverTracks {
    fn is_absent(&self) -> bool {
        self.0.is_none()
    }
}

impl TryFrom<Option<String>> for CoverTracks {
    type Error = serde_json::Error;

    fn try_from(raw: Option<String>) -> Result<Self, Self::Error> {
        raw.as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map(Self)
    }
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
        validate_metadata(Some(&self.title), self.description.as_deref())
    }
}

fn validate_metadata(title: Option<&str>, description: Option<&str>) -> Result<(), AuthFailure> {
    if title.is_some_and(|text| {
        text.trim().is_empty() || text.chars().count() > 200 || text.chars().any(char::is_control)
    }) || description.is_some_and(|text| text.chars().count() > 2000)
    {
        return Err(AuthFailure::Validation);
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistPatch {
    #[serde(default, deserialize_with = "present_string")]
    title: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    description: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    cover: Option<String>,
}

fn present_string<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

pub(crate) async fn apply_edit(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    id: &str,
    base_version: i64,
    patch: PlaylistPatch,
) -> Result<(Playlist, bool), AuthFailure> {
    if base_version < 1
        || (patch.title.is_none() && patch.description.is_none() && patch.cover.is_none())
    {
        return Err(AuthFailure::Validation);
    }
    validate_metadata(patch.title.as_deref(), patch.description.as_deref())?;
    let mut playlist = get_playlist(database, &account.user_id, id)
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;
    if playlist.revision != base_version {
        return Err(AuthFailure::SyncConflict);
    }
    if let Some(cover) = &patch.cover {
        if cover != "auto" {
            let recording = Uuid::parse_str(cover).map_err(|_| AuthFailure::Validation)?;
            if recording.to_string() != *cover {
                return Err(AuthFailure::Validation);
            }
            let member: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM playlist_items
                 WHERE user_id = ? AND playlist_id = ? AND recording_id = ? AND deleted_at IS NULL)",
            )
            .bind(&account.user_id)
            .bind(id)
            .bind(cover)
            .fetch_one(&mut *database)
            .await?;
            if !member {
                return Err(AuthFailure::Validation);
            }
        }
    }
    let title = patch.title.unwrap_or_else(|| playlist.title.clone());
    let description = patch.description.or_else(|| playlist.description.clone());
    let cover = patch.cover.or_else(|| playlist.cover.clone());
    if title == playlist.title && description == playlist.description && cover == playlist.cover {
        return Ok((playlist, true));
    }
    let revision = base_version
        .checked_add(1)
        .ok_or(AuthFailure::Unavailable)?;
    let updated = sqlx::query(
        "UPDATE playlists SET title = ?, description = ?, cover = ?, revision = ?
         WHERE user_id = ? AND id = ? AND revision = ? AND deleted_at IS NULL",
    )
    .bind(&title)
    .bind(&description)
    .bind(&cover)
    .bind(revision)
    .bind(&account.user_id)
    .bind(id)
    .bind(base_version)
    .execute(&mut *database)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AuthFailure::Unavailable);
    }
    playlist.title = title;
    playlist.description = description;
    playlist.cover = cover;
    playlist.revision = revision;
    let body = serde_json::to_string(&playlist).map_err(|_| AuthFailure::Unavailable)?;
    publish_change(database, &account.user_id, &playlist, &body).await?;
    Ok((playlist, false))
}

pub(crate) async fn apply_delete(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    id: &str,
    base_version: i64,
) -> Result<(i64, bool), AuthFailure> {
    let (version, deleted_at): (i64, Option<i64>) =
        sqlx::query_as("SELECT revision, deleted_at FROM playlists WHERE user_id = ? AND id = ?")
            .bind(&account.user_id)
            .bind(id)
            .fetch_optional(&mut *database)
            .await?
            .ok_or(AuthFailure::PlaylistNotFound)?;
    if deleted_at.is_some() {
        return Ok((version, true));
    }
    if version != base_version {
        return Err(AuthFailure::SyncConflict);
    }
    let revision = version.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let updated = sqlx::query(
        "UPDATE playlists SET deleted_at = ?, revision = ?
         WHERE user_id = ? AND id = ? AND revision = ? AND deleted_at IS NULL",
    )
    .bind(now)
    .bind(revision)
    .bind(&account.user_id)
    .bind(id)
    .bind(version)
    .execute(&mut *database)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AuthFailure::Unavailable);
    }
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, operation, created_at)
         VALUES (?, 'personal', 'playlist', ?, ?, 'delete', ?)",
    )
    .bind(&account.user_id)
    .bind(id)
    .bind(revision)
    .bind(now)
    .execute(database)
    .await?;
    Ok((revision, false))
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
        publish_change(database, &account.user_id, &playlist, &body).await?;
    }
    sqlx::query(
        "INSERT INTO playlist_receipts (user_id, device_id, request_id, playlist_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    ).bind(&account.user_id).bind(&account.device_id).bind(request_id).bind(id)
        .bind(digest.as_slice()).bind(body).execute(database).await?;
    Ok((playlist, !inserted))
}

/// Populate a newly created snapshot copy without publishing one revision per track.
pub(crate) async fn fill_snapshot(
    db: &mut SqliteConnection,
    owner: &str,
    playlist: Uuid,
    recordings: &[Uuid],
) -> Result<Playlist, AuthFailure> {
    let id = playlist.to_string();
    for (position, recording) in recordings.iter().enumerate() {
        let item = Uuid::new_v5(&playlist, recording.as_bytes());
        sqlx::query(
            "INSERT INTO playlist_items (id,user_id,playlist_id,recording_id,order_key)
             VALUES (?,?,?,?,?)",
        )
        .bind(item.to_string())
        .bind(owner)
        .bind(&id)
        .bind(recording.to_string())
        .bind((position as i64 + 1) * 1024)
        .execute(&mut *db)
        .await?;
    }
    sqlx::query("UPDATE playlists SET revision=revision+1 WHERE user_id=? AND id=?")
        .bind(owner)
        .bind(&id)
        .execute(&mut *db)
        .await?;
    let result = get_playlist(db, owner, &id)
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;
    let payload = serde_json::to_string(&result).map_err(|_| AuthFailure::Unavailable)?;
    publish_change(db, owner, &result, &payload).await?;
    Ok(result)
}

async fn publish_change(
    database: &mut SqliteConnection,
    owner: &str,
    playlist: &Playlist,
    body: &str,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?, 'personal', 'playlist', ?, ?, ?, 'upsert', ?)",
    ).bind(owner).bind(&playlist.id).bind(playlist.revision).bind(body).bind(now).execute(database).await?;
    Ok(())
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
