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
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::{
    auth::{
        idempotency_key, iso_time, local_peer, now_ms, open_sealed, require_active, seal,
        ActiveAccount, AuthFailure,
    },
    catalog::artist_identity::{self, ArtistIdentity},
    playlists::SetSaved,
};

#[derive(Clone, Copy)]
pub(crate) enum Collection {
    Album,
    Artist,
}

impl Collection {
    fn table(self) -> &'static str {
        match self {
            Self::Album => "saved_albums",
            Self::Artist => "followed_artists",
        }
    }

    fn read_table(self) -> &'static str {
        match self {
            Self::Album => self.table(),
            Self::Artist => "canonical_followed_artists",
        }
    }

    fn receipts(self) -> &'static str {
        match self {
            Self::Album => "saved_album_receipts",
            Self::Artist => "followed_artist_receipts",
        }
    }

    fn log_kind(self) -> &'static str {
        match self {
            Self::Album => "save_album",
            Self::Artist => "follow_artist",
        }
    }

    fn cursor_scope(self) -> &'static str {
        match self {
            Self::Album => "saved-albums",
            Self::Artist => "followed-artists",
        }
    }

    fn exists_sql(self) -> &'static str {
        match self {
            Self::Album => {
                "SELECT EXISTS(SELECT 1 FROM release_groups WHERE id = ? AND type = 'album')"
            }
            Self::Artist => "SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?)",
        }
    }

    fn not_found(self) -> AuthFailure {
        match self {
            Self::Album => AuthFailure::ReleaseNotFound,
            Self::Artist => AuthFailure::ArtistNotFound,
        }
    }
}

struct Collections {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route("/v1/me/albums", get(list_albums))
        .route("/v1/me/albums/{group_id}", put(set_album))
        .route("/v1/me/artists", get(list_followed))
        .route("/v1/me/artists/{artist_id}", put(set_followed))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(Arc::new(Collections { database, cursor }))
}

#[derive(sqlx::FromRow)]
struct SavedRow {
    entity_id: String,
    active: bool,
    version: i64,
    changed_at: i64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SavedState {
    pub(crate) entity_id: String,
    active: bool,
    pub(crate) version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    changed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artist: Option<ArtistIdentity>,
}

pub(crate) async fn snapshot_albums(
    database: &mut SqliteConnection,
    user: &str,
    limit: i64,
) -> Result<Vec<SavedState>, AuthFailure> {
    sqlx::query_as::<_, SavedRow>(
        "SELECT entity_id, active, version, changed_at FROM saved_albums
         WHERE user_id = ? ORDER BY entity_id LIMIT ?",
    )
    .bind(user)
    .bind(limit)
    .fetch_all(database)
    .await?
    .into_iter()
    .map(SavedState::try_from)
    .collect()
}

pub(crate) async fn snapshot_artists(
    database: &mut SqliteConnection,
    user: &str,
    limit: i64,
) -> Result<Vec<SavedState>, AuthFailure> {
    let rows = sqlx::query_as::<_, SavedRow>(
        "SELECT entity_id, active, version, changed_at FROM canonical_followed_artists
         WHERE user_id = ? ORDER BY entity_id LIMIT ?",
    )
    .bind(user)
    .bind(limit)
    .fetch_all(&mut *database)
    .await?;
    with_artist_identities(database, rows).await
}

async fn with_artist_identities(
    database: &mut SqliteConnection,
    rows: Vec<SavedRow>,
) -> Result<Vec<SavedState>, AuthFailure> {
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let mut state = SavedState::try_from(row)?;
        state.artist = Some(artist_identity::get(database, &state.entity_id).await?);
        result.push(state);
    }
    Ok(result)
}

impl TryFrom<SavedRow> for SavedState {
    type Error = AuthFailure;

    fn try_from(row: SavedRow) -> Result<Self, AuthFailure> {
        Ok(Self {
            entity_id: row.entity_id,
            active: row.active,
            version: row.version,
            changed_at: Some(iso_time(row.changed_at)?),
            artist: None,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    cursor: Option<String>,
    limit: Option<u16>,
}

async fn list_albums(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(collections): State<Arc<Collections>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    list(Collection::Album, source, collections, headers, query).await
}

async fn list_followed(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(collections): State<Arc<Collections>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    list(Collection::Artist, source, collections, headers, query).await
}

async fn list(
    collection: Collection,
    source: SocketAddr,
    collections: Arc<Collections>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) || query.cursor.as_ref().is_some_and(|c| c.len() > 4096) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = collections.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("{}/{}", collection.cursor_scope(), account.user_id);
    let (before, before_id): (i64, String) = if let Some(cursor) = query.cursor {
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value = open_sealed(&collections.cursor, &bytes, context.as_bytes())
            .map_err(|_| AuthFailure::Validation)?;
        serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?
    } else {
        (i64::MAX, String::new())
    };
    // Table names below come from a fixed match on the Collection enum, never from input.
    let mut rows: Vec<SavedRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT entity_id, active, version, changed_at FROM {}
         WHERE user_id = ? AND active = 1 AND (changed_at, entity_id) < (?, ?)
         ORDER BY changed_at DESC, entity_id DESC LIMIT ?",
        collection.read_table(),
    )))
    .bind(&account.user_id)
    .bind(before)
    .bind(before_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let tail = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let tail = json!([last.changed_at, last.entity_id]);
        Some(URL_SAFE_NO_PAD.encode(seal(&collections.cursor, &tail, context.as_bytes())?))
    } else {
        None
    };
    let items = match collection {
        Collection::Artist => with_artist_identities(&mut transaction, rows).await?,
        Collection::Album => rows
            .into_iter()
            .map(SavedState::try_from)
            .collect::<Result<Vec<_>, _>>()?,
    };
    transaction.commit().await?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = tail {
        page["next_cursor"] = json!(cursor);
    }
    Ok(response(StatusCode::OK, page))
}

async fn set_album(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(collections): State<Arc<Collections>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<SetSaved>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    set(Collection::Album, source, collections, headers, path, input).await
}

async fn set_followed(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(collections): State<Arc<Collections>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<SetSaved>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    set(
        Collection::Artist,
        source,
        collections,
        headers,
        path,
        input,
    )
    .await
}

async fn set(
    collection: Collection,
    source: SocketAddr,
    collections: Arc<Collections>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<SetSaved>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(entity) = path.map_err(|_| AuthFailure::Validation)?;
    let entity = entity.to_string();
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut transaction = collections.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let result = apply(
        &mut transaction,
        &account,
        collection,
        &entity,
        &request_id,
        input,
    )
    .await?;
    transaction.commit().await?;
    match result {
        SavedOutcome::Applied(body) | SavedOutcome::Duplicate(body) => {
            Ok(response(StatusCode::OK, body))
        }
        SavedOutcome::Conflict(current) => Ok(response(
            StatusCode::CONFLICT,
            json!({
                "code":"SYNC_CONFLICT", "request_id":Uuid::new_v4(), "retryable":false,
                "params":{"current":current},
            }),
        )),
    }
}

pub(crate) enum SavedOutcome {
    Applied(SavedState),
    Duplicate(SavedState),
    Conflict(SavedState),
}

pub(crate) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    collection: Collection,
    entity_id: &str,
    request_id: &str,
    input: SetSaved,
) -> Result<SavedOutcome, AuthFailure> {
    if input.base_version < 0 {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT digest, response FROM {}
         WHERE user_id = ? AND device_id = ? AND entity_id = ? AND request_id = ?",
        collection.receipts(),
    )))
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(entity_id)
    .bind(request_id)
    .fetch_optional(&mut *database)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        return serde_json::from_str(&body)
            .map(SavedOutcome::Duplicate)
            .map_err(|_| AuthFailure::Unavailable);
    }
    let exists: bool = sqlx::query_scalar(collection.exists_sql())
        .bind(entity_id)
        .fetch_one(&mut *database)
        .await?;
    if !exists {
        return Err(collection.not_found());
    }
    let requested_id = entity_id;
    let redirected = match collection {
        Collection::Album => None,
        Collection::Artist => {
            crate::catalog::artist_identity_groups::canonical(database, entity_id).await?
        }
    };
    let entity_id = redirected.as_deref().unwrap_or(entity_id);
    let current: Option<SavedRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT entity_id, active, version, changed_at FROM {} WHERE user_id = ? AND entity_id = ?",
        collection.read_table(),
    )))
    .bind(&account.user_id)
    .bind(entity_id)
    .fetch_optional(&mut *database)
    .await?;
    let version = current.as_ref().map_or(0, |row| row.version);
    let metadata = match collection {
        Collection::Artist => Some(artist_identity::get(database, entity_id).await?),
        Collection::Album => None,
    };
    let (mut state, changed) = match current {
        Some(row) if row.active == input.active => (SavedState::try_from(row)?, false),
        current if input.base_version != version => {
            return Ok(SavedOutcome::Conflict(match current {
                Some(row) => SavedState::try_from(row)?,
                None => SavedState {
                    entity_id: entity_id.to_owned(),
                    active: false,
                    version: 0,
                    changed_at: None,
                    artist: None,
                },
            }));
        }
        _ => {
            let row = SavedRow {
                entity_id: entity_id.to_owned(),
                active: input.active,
                version: version.checked_add(1).ok_or(AuthFailure::Unavailable)?,
                changed_at: now_ms().ok_or(AuthFailure::Unavailable)?,
            };
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "INSERT INTO {} (user_id, entity_id, active, version, changed_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT (user_id, entity_id) DO UPDATE SET active = excluded.active,
                 version = excluded.version, changed_at = excluded.changed_at",
                collection.table(),
            )))
            .bind(&account.user_id)
            .bind(&row.entity_id)
            .bind(row.active)
            .bind(row.version)
            .bind(row.changed_at)
            .execute(&mut *database)
            .await?;
            let changed_at = row.changed_at;
            let mut state = SavedState::try_from(row)?;
            state.artist = metadata.clone();
            sqlx::query(
                "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
                 VALUES (?, 'personal', ?, ?, ?, ?, 'upsert', ?)",
            )
            .bind(&account.user_id)
            .bind(collection.log_kind())
            .bind(&state.entity_id)
            .bind(state.version)
            .bind(serde_json::to_string(&state).map_err(|_| AuthFailure::Unavailable)?)
            .bind(changed_at)
            .execute(&mut *database)
            .await?;
            (state, true)
        }
    };
    state.artist = metadata;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO {} (user_id, device_id, entity_id, request_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
        collection.receipts(),
    )))
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(requested_id)
    .bind(request_id)
    .bind(digest.as_slice())
    .bind(serde_json::to_string(&state).map_err(|_| AuthFailure::Unavailable)?)
    .execute(database)
    .await?;
    Ok(if changed {
        SavedOutcome::Applied(state)
    } else {
        SavedOutcome::Duplicate(state)
    })
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
