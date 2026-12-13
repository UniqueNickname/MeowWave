use super::*;
use crate::catalog::{resolve_track, Track};

const GAP: i64 = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemsQuery {
    version: i64,
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(Serialize)]
struct Item {
    id: String,
    recording_id: String,
    position: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    added_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recording: Option<Track>,
}

#[derive(Serialize)]
struct ItemsPage {
    items: Vec<Item>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ItemsQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) || query.version < 1 {
        return Err(AuthFailure::Validation);
    }
    let id = id.to_string();
    let mut transaction = library.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let playlist = get_playlist(&mut transaction, &account.user_id, &id)
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;
    if playlist.revision != query.version {
        return Err(AuthFailure::SyncConflict);
    }
    let context = format!("items/{}/{id}/{}", account.user_id, query.version);
    let (after, start): (i64, i64) = if let Some(cursor) = query.cursor {
        if cursor.len() > 4096 {
            return Err(AuthFailure::Validation);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value = open_sealed(&library.cursor, &bytes, context.as_bytes())
            .map_err(|_| AuthFailure::Validation)?;
        serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?
    } else {
        (0, 0)
    };
    let mut rows: Vec<(String, String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT i.id, i.recording_id, i.order_key, a.added_at FROM playlist_items i
         JOIN playlist_item_additions a ON a.item_id = i.id
         WHERE i.user_id = ? AND i.playlist_id = ? AND i.deleted_at IS NULL AND i.order_key > ?
         ORDER BY i.order_key LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(&id)
    .bind(after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let (_, _, last, _) = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &library.cursor,
            &serde_json::json!([last, start + i64::from(limit)]),
            context.as_bytes(),
        )?))
    } else {
        None
    };
    let mut items = Vec::with_capacity(rows.len());
    for (position, (id, recording_id, _, added_at)) in (start..).zip(rows) {
        let recording = resolve_track(&mut transaction, &recording_id).await?;
        items.push(Item {
            id,
            recording_id,
            position,
            added_at,
            recording,
        });
    }
    transaction.commit().await?;
    Ok(response(
        StatusCode::OK,
        ItemsPage {
            items,
            has_more,
            next_cursor,
        },
    ))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ItemOperation {
    base_version: i64,
    action: Action,
    item_id: Uuid,
    recording_id: Option<Uuid>,
    after_item_id: Option<Uuid>,
    #[serde(skip)]
    allow_anchor_rebase: bool,
}

impl ItemOperation {
    pub(crate) fn movement(base_version: i64, item_id: Uuid, after_item_id: Option<Uuid>) -> Self {
        Self {
            base_version,
            action: Action::Move,
            item_id,
            recording_id: None,
            after_item_id,
            allow_anchor_rebase: false,
        }
    }

    pub(crate) fn removal(base_version: i64, item_id: Uuid) -> Self {
        Self {
            base_version,
            action: Action::Remove,
            item_id,
            recording_id: None,
            after_item_id: None,
            allow_anchor_rebase: false,
        }
    }

    pub(crate) fn synced_insertion(
        base_version: i64,
        item_id: Uuid,
        recording_id: Uuid,
        after_item_id: Option<Uuid>,
    ) -> Self {
        Self {
            base_version,
            action: Action::Insert,
            item_id,
            recording_id: Some(recording_id),
            after_item_id,
            allow_anchor_rebase: true,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Insert,
    Move,
    Remove,
}

pub(super) async fn apply(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<ItemOperation>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let mut transaction = library.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let (playlist, _) = apply_item(
        &mut transaction,
        &account,
        &id.to_string(),
        &request_id,
        input,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, playlist))
}

pub(crate) async fn apply_item(
    database: &mut SqliteConnection,
    account: &crate::auth::ActiveAccount,
    id: &str,
    request_id: &str,
    input: ItemOperation,
) -> Result<(Playlist, bool), AuthFailure> {
    let valid_action = match input.action {
        Action::Insert => {
            input.recording_id.is_some() && input.after_item_id != Some(input.item_id)
        }
        Action::Move => input.recording_id.is_none() && input.after_item_id != Some(input.item_id),
        Action::Remove => input.recording_id.is_none() && input.after_item_id.is_none(),
    };
    if input.base_version < 1 || !valid_action {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let previous = get_playlist(database, &account.user_id, id)
        .await?
        .ok_or(AuthFailure::PlaylistNotFound)?;

    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM playlist_item_receipts
         WHERE user_id = ? AND device_id = ? AND playlist_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(id)
    .bind(request_id)
    .fetch_optional(&mut *database)
    .await?;
    if let Some((saved, response_body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let playlist: Playlist =
            serde_json::from_str(&response_body).map_err(|_| AuthFailure::Unavailable)?;
        return Ok((playlist, true));
    }
    let can_rebase = input.allow_anchor_rebase
        && input.after_item_id.is_some()
        && input.base_version < previous.revision;
    if previous.revision != input.base_version && !can_rebase {
        return Err(AuthFailure::SyncConflict);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    match input.action {
        Action::Insert => insert_item(database, &account.user_id, id, &input).await?,
        Action::Move => {
            let item = input.item_id.to_string();
            let anchor = input.after_item_id.map(|uuid| uuid.to_string());
            let key = available_key(
                database,
                &account.user_id,
                id,
                anchor.as_deref(),
                Some(&item),
            )
            .await?;
            let result = sqlx::query(
                "UPDATE playlist_items SET order_key = ?
                 WHERE user_id = ? AND playlist_id = ? AND id = ? AND deleted_at IS NULL",
            )
            .bind(key)
            .bind(&account.user_id)
            .bind(id)
            .bind(item)
            .execute(&mut *database)
            .await?;
            if result.rows_affected() != 1 {
                return Err(AuthFailure::SyncConflict);
            }
        }
        Action::Remove => {
            let result = sqlx::query(
                "UPDATE playlist_items SET deleted_at = ?
                 WHERE user_id = ? AND playlist_id = ? AND id = ? AND deleted_at IS NULL",
            )
            .bind(now)
            .bind(&account.user_id)
            .bind(id)
            .bind(input.item_id.to_string())
            .execute(&mut *database)
            .await?;
            if result.rows_affected() != 1 {
                return Err(AuthFailure::SyncConflict);
            }
        }
    }
    sqlx::query(
        "UPDATE playlists SET cover = 'auto' WHERE user_id = ? AND id = ?
         AND cover IS NOT NULL AND cover <> 'auto'
         AND NOT EXISTS (SELECT 1 FROM playlist_items i WHERE i.playlist_id = playlists.id
             AND i.recording_id = playlists.cover AND i.deleted_at IS NULL)",
    )
    .bind(&account.user_id)
    .bind(id)
    .execute(&mut *database)
    .await?;
    sqlx::query("UPDATE playlists SET revision = revision + 1 WHERE user_id = ? AND id = ?")
        .bind(&account.user_id)
        .bind(id)
        .execute(&mut *database)
        .await?;
    let playlist = get_playlist(database, &account.user_id, id)
        .await?
        .ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_string(&playlist).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query("INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
                 VALUES (?, 'personal', 'playlist', ?, ?, ?, 'upsert', ?)")
        .bind(&account.user_id).bind(id).bind(playlist.revision).bind(&body)
        .bind(now).execute(&mut *database).await?;
    sqlx::query("INSERT INTO playlist_item_receipts (user_id, device_id, playlist_id, request_id, digest, response)
                 VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&account.user_id).bind(&account.device_id).bind(id).bind(request_id)
        .bind(digest.as_slice()).bind(body).execute(database).await?;
    Ok((playlist, false))
}

async fn insert_item(
    database: &mut SqliteConnection,
    user: &str,
    playlist: &str,
    input: &ItemOperation,
) -> Result<(), AuthFailure> {
    let recording = input
        .recording_id
        .ok_or(AuthFailure::Validation)?
        .to_string();
    if resolve_track(database, &recording).await?.is_none() {
        return Err(AuthFailure::TrackNotFound);
    }
    let anchor = input.after_item_id.map(|uuid| uuid.to_string());
    let key = available_key(database, user, playlist, anchor.as_deref(), None).await?;
    let result = sqlx::query(
        "INSERT INTO playlist_items (id, user_id, playlist_id, recording_id, order_key)
         VALUES (?, ?, ?, ?, ?) ON CONFLICT (id) DO NOTHING",
    )
    .bind(input.item_id.to_string())
    .bind(user)
    .bind(playlist)
    .bind(recording)
    .bind(key)
    .execute(database)
    .await?;
    if result.rows_affected() != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

async fn available_key(
    database: &mut SqliteConnection,
    user: &str,
    playlist: &str,
    anchor: Option<&str>,
    moving: Option<&str>,
) -> Result<i64, AuthFailure> {
    if let Some(key) = insertion_key(database, user, playlist, anchor, moving).await? {
        return Ok(key);
    }
    // Move active keys out of the positive range before rebuilding the unique order.
    sqlx::query("UPDATE playlist_items SET order_key = -order_key WHERE user_id = ? AND playlist_id = ? AND deleted_at IS NULL")
            .bind(user).bind(playlist).execute(&mut *database).await?;
    sqlx::query("WITH ranked AS MATERIALIZED (
                        SELECT id, row_number() OVER (ORDER BY order_key DESC) * 1024 AS new_key
                        FROM playlist_items WHERE user_id = ?1 AND playlist_id = ?2 AND deleted_at IS NULL
                     )
                     UPDATE playlist_items SET order_key = (SELECT new_key FROM ranked WHERE ranked.id = playlist_items.id)
                     WHERE user_id = ?1 AND playlist_id = ?2 AND deleted_at IS NULL")
            .bind(user).bind(playlist).execute(&mut *database).await?;
    insertion_key(database, user, playlist, anchor, moving)
        .await?
        .ok_or(AuthFailure::Unavailable)
}

async fn insertion_key(
    database: &mut SqliteConnection,
    user: &str,
    playlist: &str,
    anchor: Option<&str>,
    moving: Option<&str>,
) -> Result<Option<i64>, AuthFailure> {
    let left = if let Some(anchor) = anchor {
        sqlx::query_scalar("SELECT order_key FROM playlist_items WHERE user_id = ? AND playlist_id = ? AND id = ? AND deleted_at IS NULL")
            .bind(user).bind(playlist).bind(anchor).fetch_optional(&mut *database).await?
            .ok_or(AuthFailure::SyncConflict)?
    } else {
        0
    };
    let right: Option<i64> = sqlx::query_scalar(
        "SELECT min(order_key) FROM playlist_items
         WHERE user_id = ? AND playlist_id = ? AND order_key > ? AND deleted_at IS NULL
         AND id IS NOT ?",
    )
    .bind(user)
    .bind(playlist)
    .bind(left)
    .bind(moving)
    .fetch_one(database)
    .await?;
    Ok(match right {
        Some(right) if right - left > 1 => Some(left + (right - left) / 2),
        Some(_) => None,
        None => left.checked_add(GAP),
    })
}
