use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection};
use tauri::State;

use super::{
    cache, AuthClient, AuthError, Playlist, PlaylistInput, PlaylistInsert, PlaylistSyncStatus, Uuid,
};
use crate::auth::{
    availability::Report,
    sync_snapshot::{open_database, profile_path, require_profile, upsert_key},
    Session, Url,
};

#[derive(sqlx::FromRow)]
struct PendingEdit {
    local_seq: i64,
    op_id: String,
    #[sqlx(rename = "entity_id")]
    id: String,
    kind: String,
    payload: String,
    base_version: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TitlePayload {
    title: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::auth) struct MetadataPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::auth) title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::auth) description: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum ItemEdit {
    Insert {
        item_id: Uuid,
        recording_id: Uuid,
    },
    Move {
        item_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        after_item_id: Option<Uuid>,
    },
    Remove {
        item_id: Uuid,
    },
}

const BATCH_LIMIT: i64 = 100;
const REQUEST_LIMIT: usize = 512 * 1024;
const LISTENING_PAYLOAD_LIMIT: i64 = REQUEST_LIMIT as i64 - 1024;
const RESPONSE_LIMIT: usize = 512 * 1024;

impl PendingEdit {
    fn request(&self) -> Result<Value, AuthError> {
        let parse = |value| Uuid::parse_str(value).map_err(|_| AuthError::SyncStorageUnavailable);
        let (id, payload) = match self.kind.as_str() {
            "like" => (
                parse(&self.id)?,
                json!(
                    serde_json::from_str::<crate::auth::likes::DesiredLike>(&self.payload)
                        .map_err(|_| AuthError::SyncStorageUnavailable)?
                ),
            ),
            "availability" => (
                self.scoped_entity_id()?,
                json!(serde_json::from_str::<Report>(&self.payload)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?),
            ),
            "listening_event" => (
                self.scoped_entity_id()?,
                serde_json::from_str(&self.payload)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?,
            ),
            "playlist_create" => (
                parse(&self.id)?,
                json!(serde_json::from_str::<TitlePayload>(&self.payload)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?),
            ),
            "playlist_edit" => (
                parse(&self.id)?,
                json!(serde_json::from_str::<MetadataPatch>(&self.payload)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?),
            ),
            "playlist_delete" => (parse(&self.id)?, json!({})),
            _ => (
                parse(&self.id)?,
                json!(serde_json::from_str::<ItemEdit>(&self.payload)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?),
            ),
        };
        Ok(json!({
            "op_id": parse(&self.op_id)?,
            "local_seq": self.local_seq,
            "kind": self.kind,
            "entity_id": id,
            "base_version": self.base_version,
            "payload": payload,
        }))
    }

    fn scoped_entity_id(&self) -> Result<Uuid, AuthError> {
        self.id
            .split_once('/')
            .and_then(|(_, entity)| Uuid::parse_str(entity).ok())
            .ok_or(AuthError::SyncStorageUnavailable)
    }
}

#[derive(Deserialize)]
struct BatchReply {
    receipts: Vec<Receipt>,
}

#[derive(Deserialize)]
struct Receipt {
    op_id: Uuid,
    status: ReceiptStatus,
    version: Option<i64>,
    current: Option<serde_json::Map<String, Value>>,
    code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReceiptStatus {
    Applied,
    Duplicate,
    Conflict,
    Rejected,
    Blocked,
}

pub(in crate::auth) async fn replay(
    state: &AuthClient,
    database: &mut SqliteConnection,
    origin: &Url,
    account: Uuid,
) -> Result<bool, AuthError> {
    let device = {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        session.device
    };
    let device_scope = format!("{device}/*");
    sqlx::query(
        "UPDATE outbox SET state = 'conflict'
         WHERE kind = 'listening_event' AND state = 'pending' AND entity_id GLOB ?
           AND length(CAST(payload AS BLOB)) > ?",
    )
    .bind(&device_scope)
    .bind(LISTENING_PAYLOAD_LIMIT)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    let through: i64 = sqlx::query_scalar("SELECT coalesce(max(local_seq), 0) FROM outbox")
        .fetch_one(&mut *database)
        .await
        .map_err(cache::storage_error)?;
    let mut send_listening = true;
    loop {
        // Each entity needs its confirmed revision before its next edit can be sent.
        let batch = sqlx::query_as::<_, PendingEdit>(
            "SELECT p.local_seq, p.op_id, p.entity_id, p.kind, p.payload, p.base_version
             FROM outbox p WHERE p.state = 'pending' AND p.local_seq <= ?1
             AND (p.kind IN ('like', 'playlist_create', 'playlist_edit', 'playlist_delete')
                  OR (p.kind = 'availability' AND p.entity_id GLOB ?2)
                  OR (?3 AND p.kind = 'listening_event' AND p.entity_id GLOB ?2)
                  OR (p.kind = 'playlist_item' AND json_extract(p.payload, '$.action') IN ('insert', 'move', 'remove')))
             AND NOT EXISTS (SELECT 1 FROM outbox c WHERE c.entity_id = p.entity_id
                             AND (c.kind = p.kind OR (c.kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')
                                                  AND p.kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')))
                             AND (c.kind IN ('like', 'availability', 'playlist_create', 'playlist_edit', 'playlist_delete') OR json_extract(c.payload, '$.action') IN ('insert', 'move', 'remove'))
                             AND (c.state = 'conflict' OR (c.state = 'pending' AND c.local_seq < p.local_seq)))
             ORDER BY p.local_seq LIMIT ?4",
        ).bind(through).bind(&device_scope).bind(send_listening).bind(BATCH_LIMIT).fetch_all(&mut *database).await.map_err(cache::storage_error)?;
        if batch.is_empty() {
            break;
        }
        let (body, count) = encode_batch(&batch)?;
        let mut current = state.session.lock().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        if session.device != device {
            return Err(AuthError::AuthSessionExpired);
        }
        let reply: BatchReply = session
            .request_sync_json(state, "v1/sync/push", RESPONSE_LIMIT, |url| {
                state
                    .http
                    .post(url)
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(body.clone())
            })
            .await?;
        send_listening &= !apply_receipts(database, &batch[..count], reply.receipts).await?;
    }
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM outbox WHERE state = 'conflict'
                         AND (kind IN ('like', 'playlist_create', 'playlist_edit', 'playlist_delete')
                              OR (kind IN ('availability', 'listening_event') AND entity_id GLOB ?)
                              OR (kind = 'playlist_item' AND json_extract(payload, '$.action') IN ('insert', 'move', 'remove'))))")
        .bind(&device_scope)
        .fetch_one(database).await.map_err(cache::storage_error)
}

fn encode_batch(batch: &[PendingEdit]) -> Result<(String, usize), AuthError> {
    let mut body = String::from(r#"{"operations":["#);
    let mut count = 0;
    for edit in batch {
        let operation = edit.request()?.to_string();
        let separator = usize::from(count > 0);
        if body.len() + separator + operation.len() + 2 > REQUEST_LIMIT {
            break;
        }
        if count > 0 {
            body.push(',');
        }
        body.push_str(&operation);
        count += 1;
    }
    if count == 0 {
        return Err(AuthError::SyncStorageUnavailable);
    }
    body.push_str("]}");
    Ok((body, count))
}

async fn apply_receipts(
    database: &mut SqliteConnection,
    batch: &[PendingEdit],
    receipts: Vec<Receipt>,
) -> Result<bool, AuthError> {
    if receipts.len() != batch.len() {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let mut listening_unsupported = false;
    for (op, receipt) in batch.iter().zip(receipts) {
        if Uuid::parse_str(&op.op_id).ok() != Some(receipt.op_id) {
            return Err(AuthError::UnexpectedResponse);
        }
        if op.kind == "listening_event" {
            if receipt.version.is_some() || receipt.current.is_some() {
                return Err(AuthError::UnexpectedResponse);
            }
            if matches!(
                receipt.status,
                ReceiptStatus::Applied | ReceiptStatus::Duplicate
            ) {
                acknowledge_listening(&mut transaction, op).await?;
                continue;
            }
            if matches!(receipt.status, ReceiptStatus::Rejected)
                && receipt.code.as_deref() == Some("SYNC_OPERATION_UNSUPPORTED")
            {
                listening_unsupported = true;
                continue;
            }
        }
        match receipt.status {
            ReceiptStatus::Applied | ReceiptStatus::Duplicate => {
                let revision = receipt
                    .version
                    .filter(|v| *v > 0)
                    .ok_or(AuthError::UnexpectedResponse)?;
                let like = op.kind == "like";
                let availability = op.kind == "availability";
                let unchanged_edit = op.kind == "playlist_edit"
                    && matches!(receipt.status, ReceiptStatus::Duplicate)
                    && revision == op.base_version;
                let already_deleted = op.kind == "playlist_delete"
                    && matches!(receipt.status, ReceiptStatus::Duplicate);
                if op.kind == "playlist_delete" && receipt.current.is_some() {
                    return Err(AuthError::UnexpectedResponse);
                }
                if !unchanged_edit
                    && !already_deleted
                    && ((!like && !availability)
                        || matches!(receipt.status, ReceiptStatus::Applied))
                    && Some(revision) != op.base_version.checked_add(1)
                {
                    return Err(AuthError::UnexpectedResponse);
                }
                let confirmed_id = if like {
                    let current = receipt.current.ok_or(AuthError::UnexpectedResponse)?;
                    let id = current
                        .get("entity_id")
                        .and_then(Value::as_str)
                        .and_then(|id| Uuid::parse_str(id).ok())
                        .ok_or(AuthError::UnexpectedResponse)?;
                    crate::auth::sync_snapshot::validate_like(&current, id, revision)?;
                    let desired: crate::auth::likes::DesiredLike =
                        serde_json::from_str(&op.payload)
                            .map_err(|_| AuthError::SyncStorageUnavailable)?;
                    if current.get("active").and_then(Value::as_bool) != Some(desired.active) {
                        return Err(AuthError::UnexpectedResponse);
                    }
                    Some(id.to_string())
                } else if availability {
                    let current = receipt.current.ok_or(AuthError::UnexpectedResponse)?;
                    let desired: Report = serde_json::from_str(&op.payload)
                        .map_err(|_| AuthError::SyncStorageUnavailable)?;
                    if upsert_key("availability", op.scoped_entity_id()?, revision, &current)?
                        != op.id
                        || current.get("state") != Some(&json!(desired.state))
                    {
                        return Err(AuthError::UnexpectedResponse);
                    }
                    Some(op.id.clone())
                } else if matches!(op.kind.as_str(), "playlist_create" | "playlist_edit") {
                    let current = receipt.current.ok_or(AuthError::UnexpectedResponse)?;
                    let playlist: Playlist = serde_json::from_value(Value::Object(current))
                        .map_err(|_| AuthError::UnexpectedResponse)?;
                    let desired: MetadataPatch = serde_json::from_str(&op.payload)
                        .map_err(|_| AuthError::SyncStorageUnavailable)?;
                    if playlist.id.to_string() != op.id
                        || desired.title.is_some_and(|title| playlist.title != title)
                        || desired
                            .description
                            .is_some_and(|text| playlist.description.as_deref() != Some(&text))
                        || playlist.revision != revision
                        || (op.kind == "playlist_create" && playlist.item_count != 0)
                    {
                        return Err(AuthError::UnexpectedResponse);
                    }
                    Some(op.id.clone())
                } else {
                    None
                };
                acknowledge(&mut transaction, op, revision, confirmed_id.as_deref()).await?;
            }
            ReceiptStatus::Conflict | ReceiptStatus::Rejected | ReceiptStatus::Blocked => {
                let revision = if op.kind == "availability"
                    && matches!(receipt.status, ReceiptStatus::Conflict)
                {
                    let revision = receipt
                        .version
                        .filter(|version| *version >= 0 && *version != op.base_version)
                        .ok_or(AuthError::UnexpectedResponse)?;
                    match (revision, receipt.current) {
                        (0, None) => {}
                        (1.., Some(current))
                            if upsert_key(
                                "availability",
                                op.scoped_entity_id()?,
                                revision,
                                &current,
                            )? == op.id => {}
                        _ => return Err(AuthError::UnexpectedResponse),
                    }
                    Some(revision)
                } else {
                    None
                };
                let result = sqlx::query(
                    "UPDATE outbox SET state = 'conflict', conflict_revision = ?
                    WHERE local_seq = ? AND state = 'pending' AND op_id = ?",
                )
                .bind(revision)
                .bind(op.local_seq)
                .bind(&op.op_id)
                .execute(&mut *transaction)
                .await
                .map_err(cache::storage_error)?;
                if result.rows_affected() != 1 {
                    return Err(AuthError::SyncConflict);
                }
            }
        }
    }
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(listening_unsupported)
}

async fn acknowledge_listening(
    database: &mut SqliteConnection,
    op: &PendingEdit,
) -> Result<(), AuthError> {
    let updated = sqlx::query(
        "UPDATE playback_journal SET pending = 0
         WHERE pending = 1 AND event_id = ? AND device_id || '/' || event_id = ?",
    )
    .bind(&op.op_id)
    .bind(&op.id)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    let removed = sqlx::query(
        "DELETE FROM outbox WHERE local_seq = ? AND op_id = ? AND kind = 'listening_event' AND state = 'pending'",
    )
    .bind(op.local_seq)
    .bind(&op.op_id)
    .execute(database)
    .await
    .map_err(cache::storage_error)?;
    if updated.rows_affected() != 1 || removed.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RemovalConflict {
    op_id: String,
    item_id: Option<String>,
    action: String,
    playlist_id: String,
    playlist_title: Option<String>,
    track_title: Option<String>,
    current_revision: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct CreationConflict {
    op_id: String,
    title: String,
    server_title: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum CreationResolution {
    Discard,
    Retry,
}

#[tauri::command]
pub(crate) async fn playlist_creation_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<CreationConflict>, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = cache::open(&state, session).await?;
    read_creation_conflicts(&mut database).await
}

async fn read_creation_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<CreationConflict>, AuthError> {
    sqlx::query_as(
        "SELECT o.op_id, json_extract(o.payload, '$.title') AS title,
                json_extract(p.payload, '$.title') AS server_title
         FROM outbox o LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = o.entity_id
         WHERE o.kind = 'playlist_create' AND o.state = 'conflict' ORDER BY o.local_seq",
    ).fetch_all(database).await.map_err(cache::storage_error)
}

#[tauri::command]
pub(crate) async fn resolve_playlist_creation(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    action: CreationResolution,
) -> Result<(), AuthError> {
    let _run = state
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = cache::open(&state, session).await?;
    resolve_creation(&mut database, operation_id, action).await
}

async fn resolve_creation(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    action: CreationResolution,
) -> Result<(), AuthError> {
    let operation = operation_id.to_string();
    let result = match action {
        CreationResolution::Discard => sqlx::query(
            "DELETE FROM outbox WHERE kind = 'playlist_create' AND state = 'conflict' AND op_id = ?",
        ).bind(operation).execute(database).await,
        CreationResolution::Retry => sqlx::query(
            "UPDATE outbox SET entity_id = ?, op_id = ?, state = 'pending', base_version = 0,
                               confirmed_entity_id = NULL, confirmed_revision = NULL, conflict_revision = NULL
             WHERE kind = 'playlist_create' AND state = 'conflict' AND op_id = ?",
        ).bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string())
            .bind(operation).execute(database).await,
    }.map_err(cache::storage_error)?;
    if result.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RenameConflict {
    op_id: String,
    title: Option<String>,
    server_title: Option<String>,
    description: Option<String>,
    server_description: Option<String>,
    current_revision: Option<i64>,
    can_retry: bool,
}

#[tauri::command]
pub(crate) async fn playlist_rename_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<RenameConflict>, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = cache::open(&state, session).await?;
    read_rename_conflicts(&mut database).await
}

async fn read_rename_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<RenameConflict>, AuthError> {
    sqlx::query_as(
        "SELECT blocked.op_id, json_extract(latest.payload, '$.title') AS title,
                json_extract(latest.payload, '$.description') AS description,
                json_extract(p.payload, '$.description') AS server_description,
                json_extract(p.payload, '$.title') AS server_title, p.version AS current_revision,
                coalesce(p.version > blocked.base_version, 0) AS can_retry
         FROM outbox blocked
         JOIN local_playlist_metadata latest USING (entity_id)
         LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = blocked.entity_id
         WHERE blocked.kind = 'playlist_edit' AND blocked.state = 'conflict'
         ORDER BY blocked.local_seq",
    )
    .fetch_all(database)
    .await
    .map_err(cache::storage_error)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum RenameResolution {
    Discard,
    Retry,
}

#[tauri::command]
pub(crate) async fn resolve_playlist_rename(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    action: RenameResolution,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let _run = state
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = cache::open(&state, session).await?;
    resolve_rename(&mut database, operation_id, action, revision).await
}

async fn resolve_rename(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    action: RenameResolution,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let (sequence, entity, base, payload, cached_revision): (i64, String, i64, String, Option<i64>) =
        sqlx::query_as(
            "SELECT blocked.local_seq, blocked.entity_id, blocked.base_version, latest.payload, p.version
             FROM outbox blocked
             JOIN local_playlist_metadata latest USING (entity_id)
             LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = blocked.entity_id
             WHERE blocked.kind = 'playlist_edit' AND blocked.state = 'conflict' AND blocked.op_id = ?",
        )
        .bind(operation_id.to_string())
        .fetch_optional(&mut *transaction)
        .await
        .map_err(cache::storage_error)?
        .ok_or(AuthError::SyncConflict)?;
    if cached_revision != revision {
        return Err(AuthError::SyncConflict);
    }
    let retry = matches!(action, RenameResolution::Retry);
    if retry {
        let revision = revision
            .filter(|version| *version > base)
            .ok_or(AuthError::SyncConflict)?;
        // Keep the blocked edit's place ahead of later playlist item edits.
        sqlx::query(
            "UPDATE outbox SET op_id = ?, payload = ?, base_version = ?, state = 'pending',
                               conflict_revision = NULL
             WHERE local_seq = ?",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(payload)
        .bind(revision)
        .bind(sequence)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
    }
    sqlx::query(
        "DELETE FROM outbox WHERE kind = 'playlist_edit' AND entity_id = ?
         AND state IN ('pending', 'conflict') AND (NOT ? OR local_seq <> ?)",
    )
    .bind(entity)
    .bind(retry)
    .bind(sequence)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    transaction.commit().await.map_err(cache::storage_error)
}

#[tauri::command]
pub(crate) async fn playlist_removal_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<RemovalConflict>, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = crate::auth::sync_snapshot::profile_path(
        &state.data_root,
        &session.origin,
        session.user.id,
    );
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = cache::open(&state, session).await?;
    read_conflicts(&mut database).await
}

async fn read_conflicts(
    database: &mut SqliteConnection,
) -> Result<Vec<RemovalConflict>, AuthError> {
    sqlx::query_as(
        "SELECT o.op_id, json_extract(o.payload, '$.item_id') AS item_id, o.entity_id AS playlist_id,
                CASE WHEN o.kind = 'playlist_delete' THEN 'delete' ELSE json_extract(o.payload, '$.action') END AS action,
                json_extract(p.payload, '$.title') AS playlist_title,
                json_extract(r.payload, '$.title') AS track_title,
                CASE WHEN (o.kind = 'playlist_delete' OR item.entity_id IS NOT NULL)
                           AND p.version > o.base_version THEN p.version END AS current_revision
         FROM outbox o
         LEFT JOIN cached_entities p ON p.kind = 'playlist' AND p.entity_id = o.entity_id
         LEFT JOIN cached_entities item ON item.kind = 'playlist_item' AND item.entity_id = json_extract(o.payload, '$.item_id')
                   AND json_extract(item.payload, '$.playlist_id') = o.entity_id
         LEFT JOIN cached_entities r ON r.kind = 'recording' AND r.entity_id =
                   coalesce(json_extract(o.payload, '$.recording_id'), json_extract(item.payload, '$.recording_id'))
         WHERE o.state = 'conflict'
           AND (o.kind = 'playlist_delete'
                OR (o.kind = 'playlist_item' AND json_extract(o.payload, '$.action') IN ('insert', 'move', 'remove')))
         ORDER BY o.local_seq",
    ).fetch_all(database).await.map_err(cache::storage_error)
}

#[tauri::command]
pub(crate) async fn resolve_playlist_removal(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let _run = state
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = cache::open(&state, session).await?;
    resolve(&mut database, operation_id, revision).await
}

async fn resolve(
    database: &mut SqliteConnection,
    operation_id: Uuid,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let operation = operation_id.to_string();
    let result = if let Some(revision) = revision {
        sqlx::query("UPDATE outbox SET op_id = ?, base_version = ?, state = 'pending', conflict_revision = NULL
                     WHERE op_id = ? AND state = 'conflict' AND base_version < ?
                       AND EXISTS (SELECT 1 FROM cached_entities p WHERE p.kind = 'playlist'
                                   AND p.entity_id = outbox.entity_id AND p.version = ?)
                       AND (kind = 'playlist_delete'
                            OR (kind = 'playlist_item' AND json_extract(payload, '$.action') = 'remove'
                                AND EXISTS (SELECT 1 FROM cached_entities i WHERE i.kind = 'playlist_item'
                                            AND i.entity_id = json_extract(outbox.payload, '$.item_id')
                                            AND json_extract(i.payload, '$.playlist_id') = outbox.entity_id)))")
            .bind(Uuid::new_v4().to_string()).bind(revision).bind(operation).bind(revision).bind(revision)
            .execute(database).await
    } else {
        sqlx::query("DELETE FROM outbox WHERE op_id = ? AND state = 'conflict'
                     AND (kind = 'playlist_delete'
                          OR (kind = 'playlist_item' AND json_extract(payload, '$.action') IN ('insert', 'move', 'remove')))")
            .bind(operation).execute(database).await
    }.map_err(cache::storage_error)?;
    if result.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    Ok(())
}

async fn acknowledge(
    database: &mut SqliteConnection,
    op: &PendingEdit,
    revision: i64,
    confirmed_id: Option<&str>,
) -> Result<(), AuthError> {
    let updated = sqlx::query(
        "UPDATE outbox SET state = 'acknowledged', confirmed_revision = ?, confirmed_entity_id = ?
                             WHERE local_seq = ? AND state = 'pending' AND base_version = ? AND op_id = ?",
    )
    .bind(revision)
    .bind(confirmed_id)
    .bind(op.local_seq)
    .bind(op.base_version)
    .bind(&op.op_id)
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    if updated.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    // Later edits at this base have never been sent. Advance their base by our own change.
    sqlx::query(
        "UPDATE outbox SET base_version = ?
                 WHERE entity_id = ? AND base_version = ? AND local_seq > ? AND state = 'pending'
                 AND (kind = ?5 OR (kind IN ('playlist_edit', 'playlist_item', 'playlist_delete')
                            AND ?5 IN ('playlist_edit', 'playlist_item')))
                 AND (kind IN ('like', 'availability', 'playlist_edit', 'playlist_delete') OR json_extract(payload, '$.action') IN ('insert', 'move', 'remove'))",
    )
    .bind(revision)
    .bind(&op.id)
    .bind(op.base_version)
    .bind(op.local_seq)
    .bind(&op.kind)
    .execute(database)
    .await
    .map_err(cache::storage_error)?;
    Ok(())
}

pub(in crate::auth) async fn prune_confirmed(
    database: &mut SqliteConnection,
) -> Result<(), AuthError> {
    sqlx::query(
        "DELETE FROM outbox WHERE state = 'acknowledged'
                 AND kind IN ('playlist_edit', 'playlist_delete')
                 AND entity_id IN (
                     SELECT d.entity_id FROM outbox d
                     WHERE d.kind = 'playlist_delete' AND d.state = 'acknowledged'
                       AND NOT EXISTS (SELECT 1 FROM cached_entities p
                                       WHERE p.kind = 'playlist' AND p.entity_id = d.entity_id)
                 )",
    )
    .execute(&mut *database)
    .await
    .map_err(cache::storage_error)?;
    sqlx::query("DELETE FROM outbox
                 WHERE state = 'acknowledged' AND kind = 'playlist_item'
                   AND (json_extract(payload, '$.action') IN ('insert', 'move')
                   OR (json_extract(payload, '$.action') = 'remove' AND NOT EXISTS (
                       SELECT 1 FROM cached_entities item WHERE item.kind = 'playlist_item'
                       AND item.entity_id = json_extract(outbox.payload, '$.item_id')
                       AND json_extract(item.payload, '$.playlist_id') = outbox.entity_id
                   )))
                   AND NOT EXISTS (
                       SELECT 1 FROM cached_entities playlist WHERE playlist.kind = 'playlist'
                       AND playlist.entity_id = outbox.entity_id AND playlist.version < outbox.confirmed_revision
                   )")
        .execute(&mut *database).await.map_err(cache::storage_error)?;
    sqlx::query("DELETE FROM outbox WHERE kind IN ('like', 'availability', 'playlist_create', 'playlist_edit') AND state = 'acknowledged'
                 AND EXISTS (SELECT 1 FROM cached_entities
                   WHERE kind = CASE WHEN outbox.kind IN ('playlist_create', 'playlist_edit') THEN 'playlist' ELSE outbox.kind END
                   AND entity_id = outbox.confirmed_entity_id AND version >= outbox.confirmed_revision)")
        .execute(database).await.map_err(cache::storage_error)?;
    Ok(())
}

pub(super) async fn create(
    state: &AuthClient,
    session: &Session,
    input: PlaylistInput,
    operation_id: Uuid,
) -> Result<Playlist, AuthError> {
    if !session.can_read_offline() {
        return Err(if session.offline.is_some() {
            AuthError::AuthSessionExpired
        } else {
            AuthError::ServerUnreachable
        });
    }
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    let mut database = open_database(&path).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let id = input.id.to_string();
    let key = operation_id.to_string();
    let payload = json!(TitlePayload { title: input.title }).to_string();
    sqlx::query(
        "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
                 VALUES ('playlist_create', ?, ?, 0, ?) ON CONFLICT DO NOTHING",
    )
    .bind(&id)
    .bind(&key)
    .bind(&payload)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    let matches: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE kind = 'playlist_create'
                       AND entity_id = ? AND op_id = ? AND payload = ?)",
    )
    .bind(&id)
    .bind(key)
    .bind(payload)
    .fetch_one(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    if !matches {
        return Err(AuthError::SyncConflict);
    }
    let playlist = cache::projected_playlist(&mut transaction, &id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}

pub(in crate::auth) async fn delete(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
) -> Result<(), AuthError> {
    if base_version < 1 {
        return Err(AuthError::ValidationFailed);
    }
    let id = playlist_id.to_string();
    let operation = operation_id.to_string();
    let mut database = cache::open(state, session).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let saved: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, state FROM outbox WHERE op_id = ?")
            .bind(&operation)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity, status)) = saved {
        if kind != "playlist_delete" || entity != id || status == "conflict" {
            return Err(AuthError::SyncConflict);
        }
        return Ok(());
    }
    let playlist = cache::projected_playlist(&mut transaction, &id).await?;
    if playlist.revision != base_version || playlist.creation_status.is_some() {
        return Err(AuthError::SyncConflict);
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE entity_id = ? AND state = 'conflict'
                       AND kind IN ('playlist_edit', 'playlist_item', 'playlist_delete'))",
    )
    .bind(&id)
    .fetch_one(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    if blocked {
        return Err(AuthError::SyncConflict);
    }
    let revision = known_playlist_revision(&mut transaction, &id, base_version).await?;
    sqlx::query(
        "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
         VALUES ('playlist_delete', ?, ?, ?, '{}')",
    )
    .bind(id)
    .bind(operation)
    .bind(revision)
    .execute(&mut *transaction)
    .await
    .map_err(cache::storage_error)?;
    transaction.commit().await.map_err(cache::storage_error)
}

pub(in crate::auth) async fn edit_metadata(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    patch: MetadataPatch,
) -> Result<Playlist, AuthError> {
    if base_version < 1
        || (patch.title.is_none() && patch.description.is_none())
        || patch.title.as_ref().is_some_and(|title| {
            title.trim().is_empty()
                || title.chars().count() > 200
                || title.chars().any(char::is_control)
        })
        || patch
            .description
            .as_ref()
            .is_some_and(|description| description.chars().count() > 2000)
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut database = cache::open(state, session).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let id = playlist_id.to_string();
    let operation = operation_id.to_string();
    let payload = json!(patch).to_string();
    let saved: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, payload FROM outbox WHERE op_id = ?")
            .bind(&operation)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity, body)) = saved {
        if kind != "playlist_edit" || entity != id || body != payload {
            return Err(AuthError::SyncConflict);
        }
    } else {
        let playlist = cache::projected_playlist(&mut transaction, &id).await?;
        if playlist.revision != base_version
            || playlist.creation_status.is_some()
            || matches!(playlist.metadata_status, Some(PlaylistSyncStatus::Conflict))
        {
            return Err(AuthError::SyncConflict);
        }
        let revision = known_playlist_revision(&mut transaction, &id, base_version).await?;
        sqlx::query(
            "INSERT INTO outbox (kind, entity_id, op_id, base_version, payload)
                     VALUES ('playlist_edit', ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(operation)
        .bind(revision)
        .bind(payload)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
    }
    let playlist = cache::projected_playlist(&mut transaction, &id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}

async fn known_playlist_revision(
    database: &mut SqliteConnection,
    id: &str,
    cached_revision: i64,
) -> Result<i64, AuthError> {
    sqlx::query_scalar("SELECT max(?, coalesce(max(confirmed_revision), 0)) FROM outbox
        WHERE entity_id = ? AND kind IN ('playlist_edit', 'playlist_item') AND state = 'acknowledged'")
        .bind(cached_revision).bind(id).fetch_one(database).await.map_err(cache::storage_error)
}

pub(super) async fn remove(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        ItemEdit::Remove { item_id },
    )
    .await
}

pub(super) async fn insert(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    input: PlaylistInsert,
) -> Result<Playlist, AuthError> {
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        input.base_version,
        ItemEdit::Insert {
            item_id: input.item_id,
            recording_id: input.recording_id,
        },
    )
    .await
}

pub(super) async fn move_item(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    after_item_id: Option<Uuid>,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    if after_item_id == Some(item_id) {
        return Err(AuthError::ValidationFailed);
    }
    enqueue(
        state,
        session,
        playlist_id,
        operation_id,
        base_version,
        ItemEdit::Move {
            item_id,
            after_item_id,
        },
    )
    .await
}

async fn enqueue(
    state: &AuthClient,
    session: &Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    edit: ItemEdit,
) -> Result<Playlist, AuthError> {
    if base_version < 1 {
        return Err(AuthError::ValidationFailed);
    }
    let playlist_id = playlist_id.to_string();
    let operation_id = operation_id.to_string();
    let payload = serde_json::to_string(&edit).map_err(|_| AuthError::SyncStorageUnavailable)?;
    let insertion = matches!(edit, ItemEdit::Insert { .. });
    let mut database = cache::open(state, session).await?;
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(cache::storage_error)?;
    let saved: Option<(String, String, i64, String)> =
        sqlx::query_as("SELECT kind, entity_id, base_version, payload FROM outbox WHERE op_id = ?")
            .bind(&operation_id)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(cache::storage_error)?;
    if let Some((kind, entity_id, version, previous)) = saved {
        if kind != "playlist_item"
            || entity_id != playlist_id
            || (matches!(edit, ItemEdit::Remove { .. }) && version < base_version)
            || previous != payload
        {
            return Err(AuthError::SyncConflict);
        }
    } else {
        let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
        if playlist.revision != base_version || playlist.creation_status.is_some() {
            return Err(AuthError::SyncConflict);
        }
        let valid: bool = match edit {
            ItemEdit::Remove { item_id } => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'playlist_item' AND entity_id = ?
                 AND json_extract(payload, '$.playlist_id') = ?)",
            ).bind(item_id.to_string()).bind(&playlist_id).fetch_one(&mut *transaction).await,
            ItemEdit::Insert { item_id, recording_id } => sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'recording' AND entity_id = ?)
                 AND NOT EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'playlist_item' AND entity_id = ?)",
            ).bind(recording_id.to_string()).bind(item_id.to_string()).fetch_one(&mut *transaction).await,
            ItemEdit::Move { item_id, after_item_id } => sqlx::query_scalar(
                "SELECT count(*) = 1 + (?3 IS NOT NULL) FROM visible_playlist_items
                 WHERE json_extract(payload, '$.playlist_id') = ?1 AND entity_id IN (?2, ?3)",
            ).bind(&playlist_id).bind(item_id.to_string()).bind(after_item_id.map(|id| id.to_string()))
                .fetch_one(&mut *transaction).await,
        }.map_err(cache::storage_error)?;
        if !valid {
            return Err(AuthError::SyncConflict);
        }
        let revision =
            known_playlist_revision(&mut transaction, &playlist_id, base_version).await?;
        let saved = sqlx::query(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
                     VALUES (?, 'playlist_item', ?, ?, ?) ON CONFLICT DO NOTHING",
        )
        .bind(operation_id)
        .bind(&playlist_id)
        .bind(revision)
        .bind(payload)
        .execute(&mut *transaction)
        .await
        .map_err(cache::storage_error)?;
        if insertion && saved.rows_affected() != 1 {
            return Err(AuthError::SyncConflict);
        }
    }
    let playlist = cache::projected_playlist(&mut transaction, &playlist_id).await?;
    transaction.commit().await.map_err(cache::storage_error)?;
    Ok(playlist)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::sync_snapshot::open_database;
    use crate::auth::{Role, Status, User};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    use zeroize::Zeroizing;

    #[test]
    fn batches_large_listening_payloads_within_the_request_limit() {
        let device = Uuid::new_v4();
        let ranges: Vec<_> = (0..512)
            .map(|index| {
                let start = 10_000_000 + index * 1000;
                json!({"start_ms":start,"end_ms":start + 500})
            })
            .collect();
        let edits: Vec<_> = (1..=BATCH_LIMIT)
            .map(|local_seq| {
                let event = Uuid::new_v4();
                PendingEdit {
                    local_seq,
                    op_id: event.to_string(),
                    id: format!("{device}/{event}"),
                    kind: "listening_event".to_owned(),
                    payload: json!({"event_id":event,"ranges":ranges}).to_string(),
                    base_version: 0,
                }
            })
            .collect();
        let mut next = 0;
        while next < edits.len() {
            let (body, count) = encode_batch(&edits[next..]).unwrap();
            assert!(body.len() <= REQUEST_LIMIT);
            assert!(count < edits.len());
            let parsed: Value = serde_json::from_str(&body).unwrap();
            let operations = parsed["operations"].as_array().unwrap();
            assert_eq!(operations.len(), count);
            for (operation, edit) in operations.iter().zip(&edits[next..next + count]) {
                assert_eq!(operation["local_seq"], edit.local_seq);
                assert_eq!(operation["op_id"], edit.op_id);
                assert_eq!(operation["entity_id"], edit.op_id);
            }
            next += count;
        }
    }

    #[test]
    fn creation_review_keeps_the_server_copy_and_replaces_only_the_conflicted_operation() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("sync.sqlite");
            let mut database = open_database(&path).await.unwrap();
            let [playlist, operation, unrelated, pending] = std::array::from_fn(|_| Uuid::new_v4());
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 5, ?)")
                .bind(playlist.to_string())
                .bind(
                    json!({"id":playlist,"title":"Server mix","revision":5,"item_count":0})
                        .to_string(),
                )
                .execute(&mut database)
                .await
                .unwrap();
            for (id, op, kind, state, title) in [
                (
                    playlist,
                    operation,
                    "playlist_create",
                    "conflict",
                    "Draft mix",
                ),
                (Uuid::new_v4(), unrelated, "like", "conflict", "Unrelated"),
                (
                    Uuid::new_v4(),
                    pending,
                    "playlist_create",
                    "pending",
                    "Pending mix",
                ),
            ] {
                sqlx::query("INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state) VALUES (?,?,?,0,?,?)")
                    .bind(kind).bind(id.to_string()).bind(op.to_string()).bind(json!({"title":title}).to_string())
                    .bind(state).execute(&mut database).await.unwrap();
            }
            let conflicts = read_creation_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0].op_id, operation.to_string());
            assert_eq!(conflicts[0].title, "Draft mix");
            assert_eq!(conflicts[0].server_title.as_deref(), Some("Server mix"));
            for id in [unrelated, pending] {
                assert_eq!(
                    resolve_creation(&mut database, id, CreationResolution::Discard).await,
                    Err(AuthError::SyncConflict)
                );
            }
            sqlx::query(
                "CREATE TRIGGER reject_retry BEFORE UPDATE ON outbox
                         BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
            )
            .execute(&mut database)
            .await
            .unwrap();
            assert_eq!(
                resolve_creation(&mut database, operation, CreationResolution::Retry).await,
                Err(AuthError::SyncStorageUnavailable)
            );
            assert_eq!(
                read_creation_conflicts(&mut database).await.unwrap()[0].op_id,
                operation.to_string()
            );
            sqlx::query("DROP TRIGGER reject_retry")
                .execute(&mut database)
                .await
                .unwrap();
            resolve_creation(&mut database, operation, CreationResolution::Retry)
                .await
                .unwrap();
            assert_eq!(
                resolve_creation(&mut database, operation, CreationResolution::Discard).await,
                Err(AuthError::SyncConflict)
            );
            database.close().await.unwrap();
            let mut database = open_database(&path).await.unwrap();
            let retry: PendingEdit = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE kind = 'playlist_create' AND state = 'pending' AND local_seq = 1",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_ne!(retry.op_id, operation.to_string());
            assert_ne!(retry.id, playlist.to_string());
            assert_eq!(
                retry.request().unwrap()["payload"],
                json!({"title":"Draft mix"})
            );
            assert_eq!(retry.base_version, 0);
            sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
                .bind(&retry.op_id)
                .execute(&mut database)
                .await
                .unwrap();
            resolve_creation(
                &mut database,
                retry.op_id.parse().unwrap(),
                CreationResolution::Discard,
            )
            .await
            .unwrap();
            assert!(read_creation_conflicts(&mut database)
                .await
                .unwrap()
                .is_empty());
            let server: String = sqlx::query_scalar(
                "SELECT json_extract(payload, '$.title')
                FROM projected_playlists WHERE entity_id = ?",
            )
            .bind(playlist.to_string())
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(server, "Server mix");
            let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(remaining, 2);
        });
    }

    #[test]
    fn reviews_playlist_deletion_against_the_current_cached_revision() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let mut database = open_database(&directory.path().join("sync.sqlite"))
                .await
                .unwrap();
            let [playlist, removed, operation, discard] = std::array::from_fn(|_| Uuid::new_v4());
            for (id, key) in [(playlist, operation), (removed, discard)] {
                sqlx::query(
                    "INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state)
                             VALUES ('playlist_delete',?,?,2,'{}','conflict')",
                )
                .bind(id.to_string())
                .bind(key.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            }
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 5, ?)")
                .bind(playlist.to_string())
                .bind(
                    json!({"id":playlist,"title":"Updated mix","revision":5,"item_count":0})
                        .to_string(),
                )
                .execute(&mut database)
                .await
                .unwrap();

            let conflicts = read_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts.len(), 2);
            assert_eq!(conflicts[0].action, "delete");
            assert_eq!(conflicts[0].item_id, None);
            assert_eq!(conflicts[0].playlist_title.as_deref(), Some("Updated mix"));
            assert_eq!(conflicts[0].current_revision, Some(5));
            assert_eq!(conflicts[1].current_revision, None);
            assert_eq!(
                resolve(&mut database, discard, Some(5)).await,
                Err(AuthError::SyncConflict)
            );
            assert_eq!(
                resolve(&mut database, operation, Some(4)).await,
                Err(AuthError::SyncConflict)
            );
            resolve(&mut database, discard, None).await.unwrap();
            resolve(&mut database, operation, Some(5)).await.unwrap();
            assert!(read_conflicts(&mut database).await.unwrap().is_empty());
            let retry: PendingEdit = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE state = 'pending'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(retry.local_seq, 1);
            assert_ne!(retry.op_id, operation.to_string());
            assert_eq!(retry.base_version, 5);
            assert_eq!(retry.id, playlist.to_string());
            assert_eq!(retry.request().unwrap()["payload"], json!({}));
            assert_eq!(
                resolve(&mut database, operation, None).await,
                Err(AuthError::SyncConflict)
            );
            let visible: i64 = sqlx::query_scalar("SELECT count(*) FROM playlist_cards")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(visible, 0);
        });
    }

    #[test]
    fn reviews_latest_rename_and_preserves_item_edits() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("sync.sqlite");
            let mut database = open_database(&path).await.unwrap();
            let [playlist, blocked, latest, item] = std::array::from_fn(|_| Uuid::new_v4());
            let entity = playlist.to_string();
            for (op, kind, payload, state) in [
                (
                    blocked,
                    "playlist_edit",
                    json!({"title":"First mix","description":"Local notes"}),
                    "conflict",
                ),
                (
                    item,
                    "playlist_item",
                    json!({"action":"remove","item_id":item}),
                    "pending",
                ),
                (
                    latest,
                    "playlist_edit",
                    json!({"title":"Latest mix"}),
                    "pending",
                ),
            ] {
                sqlx::query("INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state) VALUES (?,?,?,3,?,?)")
                    .bind(kind).bind(&entity).bind(op.to_string()).bind(payload.to_string())
                    .bind(state).execute(&mut database).await.unwrap();
            }
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 3, ?)")
                .bind(&entity)
                .bind(
                    json!({"id":playlist,"title":"Server mix","revision":3,"item_count":0})
                        .to_string(),
                )
                .execute(&mut database)
                .await
                .unwrap();
            let conflicts = read_rename_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts.len(), 1);
            assert_eq!(conflicts[0].op_id, blocked.to_string());
            assert_eq!(conflicts[0].title.as_deref(), Some("Latest mix"));
            assert_eq!(conflicts[0].description.as_deref(), Some("Local notes"));
            assert_eq!(conflicts[0].server_title.as_deref(), Some("Server mix"));
            assert!(!conflicts[0].can_retry);
            assert_eq!(
                resolve_rename(&mut database, blocked, RenameResolution::Retry, Some(3)).await,
                Err(AuthError::SyncConflict)
            );
            sqlx::query("UPDATE cached_entities SET version = 5, payload = json_set(payload, '$.revision', 5)")
                .execute(&mut database).await.unwrap();
            let conflicts = read_rename_conflicts(&mut database).await.unwrap();
            assert!(conflicts[0].can_retry);
            assert_eq!(conflicts[0].current_revision, Some(5));
            assert_eq!(
                resolve_rename(&mut database, blocked, RenameResolution::Discard, Some(3)).await,
                Err(AuthError::SyncConflict)
            );
            resolve_rename(&mut database, blocked, RenameResolution::Retry, Some(5))
                .await
                .unwrap();
            database.close().await.unwrap();
            let mut database = open_database(&path).await.unwrap();
            let operations: Vec<PendingEdit> = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE state = 'pending' ORDER BY local_seq",
            )
            .fetch_all(&mut database)
            .await
            .unwrap();
            assert_eq!(operations.len(), 2);
            let retry = &operations[0];
            assert_eq!(retry.local_seq, 1);
            assert_eq!(retry.id, entity);
            assert_ne!(retry.op_id, blocked.to_string());
            assert_ne!(retry.op_id, latest.to_string());
            assert_eq!(retry.base_version, 5);
            assert_eq!(
                retry.request().unwrap()["payload"],
                json!({"title":"Latest mix","description":"Local notes"})
            );
            assert_eq!(operations[1].op_id, item.to_string());
            assert_eq!(operations[1].base_version, 3);
            let mut projection = database.begin().await.unwrap();
            assert_eq!(
                cache::projected_playlist(&mut projection, &entity)
                    .await
                    .unwrap()
                    .title,
                "Latest mix"
            );
            projection.commit().await.unwrap();

            sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
                .bind(&retry.op_id)
                .execute(&mut database)
                .await
                .unwrap();
            sqlx::query("DELETE FROM cached_entities")
                .execute(&mut database)
                .await
                .unwrap();
            let conflicts = read_rename_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts[0].server_title, None);
            assert!(!conflicts[0].can_retry);
            resolve_rename(
                &mut database,
                retry.op_id.parse().unwrap(),
                RenameResolution::Discard,
                None,
            )
            .await
            .unwrap();
            let remaining: Vec<String> = sqlx::query_scalar("SELECT op_id FROM outbox")
                .fetch_all(&mut database)
                .await
                .unwrap();
            assert_eq!(remaining, vec![item.to_string()]);
        });
    }

    #[test]
    fn invalid_receipt_rolls_back_the_batch() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let mut database = open_database(&directory.path().join("sync.sqlite"))
                .await
                .unwrap();
            let mut batch = Vec::new();
            let (device, recording) = (Uuid::new_v4(), Uuid::new_v4());
            for (local_seq, kind, id, payload) in [
                (
                    1,
                    "playlist_item",
                    Uuid::new_v4().to_string(),
                    json!({"action":"remove","item_id":Uuid::new_v4()}),
                ),
                (
                    2,
                    "availability",
                    format!("{device}/{recording}"),
                    json!({"state":"available"}),
                ),
            ] {
                let op = PendingEdit {
                    local_seq,
                    op_id: Uuid::new_v4().to_string(),
                    id,
                    kind: kind.into(),
                    payload: payload.to_string(),
                    base_version: 1,
                };
                sqlx::query(
                    "INSERT INTO outbox (local_seq, op_id, kind, entity_id, base_version, payload)
                             VALUES (?, ?, ?, ?, ?, ?)",
                )
                .bind(op.local_seq)
                .bind(&op.op_id)
                .bind(&op.kind)
                .bind(&op.id)
                .bind(op.base_version)
                .bind(&op.payload)
                .execute(&mut database)
                .await
                .unwrap();
                batch.push(op);
            }
            let receipts = vec![
                Receipt {
                    op_id: Uuid::parse_str(&batch[0].op_id).unwrap(),
                    status: ReceiptStatus::Applied,
                    code: None,
                    version: Some(2),
                    current: None,
                },
                Receipt {
                    op_id: Uuid::parse_str(&batch[1].op_id).unwrap(),
                    status: ReceiptStatus::Applied,
                    code: None,
                    version: Some(2),
                    current: json!({"recording_id":recording,"device_id":Uuid::new_v4(),
                        "state":"available","updated_at":"2026-01-01T00:00:00Z"})
                    .as_object()
                    .cloned(),
                },
            ];
            assert_eq!(
                apply_receipts(&mut database, &batch, receipts).await,
                Err(AuthError::UnexpectedResponse)
            );
            let pending: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM outbox WHERE state = 'pending' AND confirmed_revision IS NULL",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(pending, 2);
        });
    }

    #[test]
    #[cfg(windows)]
    fn availability_conflict_requeues_only_the_fresh_observation_after_restart() {
        use crate::auth::availability::{self, FileState};

        async fn enqueue(
            database: &mut SqliteConnection,
            device: Uuid,
            recording: Uuid,
            state: FileState,
        ) -> Result<(), sqlx::Error> {
            let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
            availability::enqueue(&mut transaction, device, recording, state).await?;
            transaction.commit().await
        }

        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("sync.sqlite");
            let mut database = open_database(&path).await.unwrap();
            let (device, recording, other_device) =
                (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let key = format!("{device}/{recording}");
            enqueue(&mut database, device, recording, FileState::Available)
                .await
                .unwrap();
            enqueue(&mut database, device, recording, FileState::Missing)
                .await
                .unwrap();
            enqueue(&mut database, other_device, recording, FileState::Available)
                .await
                .unwrap();
            let first: PendingEdit = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox WHERE local_seq = 1",
            ).fetch_one(&mut database).await.unwrap();
            let receipt = |reporter| Receipt {
                op_id: first.op_id.parse().unwrap(),
                status: ReceiptStatus::Conflict,
                code: None,
                version: Some(5),
                current: json!({"device_id":reporter, "recording_id":recording,
                    "state":"missing","updated_at":"2026-01-01T00:00:00Z"})
                .as_object()
                .cloned(),
            };
            assert_eq!(
                apply_receipts(
                    &mut database,
                    std::slice::from_ref(&first),
                    vec![receipt(other_device)]
                )
                .await,
                Err(AuthError::UnexpectedResponse)
            );
            apply_receipts(
                &mut database,
                std::slice::from_ref(&first),
                vec![receipt(device)],
            )
            .await
            .unwrap();
            database.close().await.unwrap();
            let mut database = open_database(&path).await.unwrap();
            sqlx::query(
                "CREATE TRIGGER reject_retry BEFORE INSERT ON outbox
                         BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
            )
            .execute(&mut database)
            .await
            .unwrap();
            assert!(
                enqueue(&mut database, device, recording, FileState::Available)
                    .await
                    .is_err()
            );
            let before: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(before, 3);
            sqlx::query("DROP TRIGGER reject_retry")
                .execute(&mut database)
                .await
                .unwrap();
            enqueue(&mut database, device, recording, FileState::Available)
                .await
                .unwrap();
            enqueue(&mut database, device, recording, FileState::Available)
                .await
                .unwrap();
            let retry: Vec<PendingEdit> = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE entity_id = ? AND state = 'pending'",
            )
            .bind(&key)
            .fetch_all(&mut database)
            .await
            .unwrap();
            assert_eq!(retry.len(), 1);
            assert_ne!(retry[0].op_id, first.op_id);
            assert!(retry[0].local_seq > 3);
            assert_eq!(retry[0].base_version, 5);
            assert_eq!(retry[0].payload, r#"{"state":"available"}"#);
            let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(remaining, 2);
            apply_receipts(
                &mut database,
                &retry,
                vec![Receipt {
                    op_id: retry[0].op_id.parse().unwrap(),
                    status: ReceiptStatus::Conflict,
                    code: None,
                    version: Some(0),
                    current: None,
                }],
            )
            .await
            .unwrap();
            enqueue(&mut database, device, recording, FileState::Missing)
                .await
                .unwrap();
            let recovered: PendingEdit = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox WHERE entity_id = ?",
            ).bind(&key).fetch_one(&mut database).await.unwrap();
            assert_eq!(recovered.base_version, 0);
            assert_eq!(recovered.payload, r#"{"state":"missing"}"#);
            apply_receipts(
                &mut database,
                std::slice::from_ref(&recovered),
                vec![Receipt {
                    op_id: recovered.op_id.parse().unwrap(),
                    status: ReceiptStatus::Applied,
                    code: None,
                    version: Some(1),
                    current: json!({"device_id":device,"recording_id":recording,"state":"missing",
                    "updated_at":"2026-01-01T00:00:00Z"})
                    .as_object()
                    .cloned(),
                }],
            )
            .await
            .unwrap();
            enqueue(&mut database, device, recording, FileState::Available)
                .await
                .unwrap();
            let subsequent: PendingEdit = sqlx::query_as(
                "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE entity_id = ? AND state = 'pending'",
            )
            .bind(&key)
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(subsequent.base_version, 1);
            apply_receipts(
                &mut database,
                std::slice::from_ref(&subsequent),
                vec![Receipt {
                    op_id: subsequent.op_id.parse().unwrap(),
                    status: ReceiptStatus::Rejected,
                    code: None,
                    version: None,
                    current: None,
                }],
            )
            .await
            .unwrap();
            enqueue(&mut database, device, recording, FileState::Missing)
                .await
                .unwrap();
            let withheld: String = sqlx::query_scalar("SELECT state FROM outbox WHERE op_id = ?")
                .bind(&subsequent.op_id)
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(withheld, "conflict");
        });
    }

    #[test]
    fn replay_blocks_later_edits_until_an_insertion_conflict_is_cancelled() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("sync.sqlite");
            let mut database = open_database(&path).await.unwrap();
            let (playlist, item, account) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            let operation = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
                         VALUES (?, 'playlist_item', ?, 1, ?), (?, 'playlist_item', ?, 1, ?)",
            )
            .bind(operation.to_string())
            .bind(playlist.to_string())
            .bind(
                json!({"action":"insert","item_id":item,"recording_id":Uuid::new_v4()}).to_string(),
            )
            .bind(Uuid::new_v4().to_string())
            .bind(playlist.to_string())
            .bind(json!({"action":"remove","item_id":Uuid::new_v4()}).to_string())
            .execute(&mut database)
            .await
            .unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin =
                Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            *state.session.lock().await = Some(Session {
                origin: origin.clone(),
                device: Uuid::new_v4(),
                access: Zeroizing::new("x".repeat(43)),
                refresh: Zeroizing::new("y".repeat(43)),
                pending_refresh: None,
                offline: None,
                user: User {
                    id: account,
                    username: "test".into(),
                    role: Role::User,
                    status: Status::Active,
                    version: 1,
                },
            });
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                drop(listener);
                let mut lines = BufReader::new(&stream).lines();
                assert!(lines
                    .next()
                    .unwrap()
                    .unwrap()
                    .starts_with("POST /v1/sync/push "));
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = json!({"receipts":[{"op_id":operation,"status":"conflict","code":"SYNC_CONFLICT"}]}).to_string();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            });
            assert!(replay(&state, &mut database, &origin, account)
                .await
                .unwrap());
            server.join().unwrap();
            drop(database);
            let mut database = open_database(&path).await.unwrap();
            assert!(replay(&state, &mut database, &origin, account)
                .await
                .unwrap());
            let states: Vec<String> =
                sqlx::query_scalar("SELECT state FROM outbox ORDER BY local_seq")
                    .fetch_all(&mut database)
                    .await
                    .unwrap();
            assert_eq!(states, ["conflict", "pending"]);
            let conflicts = read_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts[0].action, "insert");
            resolve(&mut database, operation, None).await.unwrap();
            assert!(read_conflicts(&mut database).await.unwrap().is_empty());
        });
    }

    #[test]
    fn conflict_confirmation_checks_the_reviewed_revision_and_replaces_the_key() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("sync.sqlite");
            let mut database = open_database(&path).await.unwrap();
            let (playlist, item, operation) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
            sqlx::query(
                "INSERT INTO cached_entities VALUES
                         ('playlist', ?1, 3, json_object('title', 'Mine')),
                         ('playlist_item', ?2, 3, json_object('playlist_id', ?1))",
            )
            .bind(playlist.to_string())
            .bind(item.to_string())
            .execute(&mut database)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload, state)
                         VALUES (?, 'playlist_item', ?, 1, ?, 'conflict')",
            )
            .bind(operation.to_string())
            .bind(playlist.to_string())
            .bind(json!({"action":"remove","item_id":item}).to_string())
            .execute(&mut database)
            .await
            .unwrap();
            drop(database);
            let mut database = open_database(&path).await.unwrap();
            let review = read_conflicts(&mut database).await.unwrap();
            assert_eq!(review[0].current_revision, Some(3));
            assert_eq!(
                resolve(&mut database, operation, Some(2)).await,
                Err(AuthError::SyncConflict)
            );
            resolve(&mut database, operation, Some(3)).await.unwrap();
            let (new_key, revision, state): (String, i64, String) =
                sqlx::query_as("SELECT op_id, base_version, state FROM outbox")
                    .fetch_one(&mut database)
                    .await
                    .unwrap();
            assert_ne!(new_key, operation.to_string());
            assert_eq!((revision, state.as_str()), (3, "pending"));
            assert!(read_conflicts(&mut database).await.unwrap().is_empty());
            assert_eq!(
                resolve(&mut database, operation, None).await,
                Err(AuthError::SyncConflict)
            );
            sqlx::query("UPDATE outbox SET state = 'conflict'")
                .execute(&mut database)
                .await
                .unwrap();
            sqlx::query("DELETE FROM cached_entities WHERE kind = 'playlist_item'")
                .execute(&mut database)
                .await
                .unwrap();
            let key = Uuid::parse_str(&new_key).unwrap();
            assert!(read_conflicts(&mut database).await.unwrap()[0]
                .current_revision
                .is_none());
            assert_eq!(
                resolve(&mut database, key, Some(3)).await,
                Err(AuthError::SyncConflict)
            );
            resolve(&mut database, key, None).await.unwrap();
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(count, 0);
        });
    }
}
