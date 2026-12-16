use serde_json::{json, Value};
use sqlx::{Connection, SqliteConnection};

use super::{
    acknowledge, acknowledge_listening, cache, upsert_key, AuthError, MetadataPatch, PendingEdit,
    Playlist, Receipt, ReceiptStatus, Report, Uuid,
};

pub(in crate::library::playlists::outbox) async fn apply_receipts(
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
                let like = matches!(op.kind.as_str(), "like" | "save_album" | "follow_artist");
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
                    crate::library::projection_keys::validate_like(&current, id, revision)?;
                    if matches!(op.kind.as_str(), "save_album" | "follow_artist")
                        && id.to_string() != op.id
                    {
                        return Err(AuthError::UnexpectedResponse);
                    }
                    let desired: crate::library::likes::DesiredLike =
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
                        || desired
                            .cover
                            .is_some_and(|cover| playlist.cover.as_deref() != Some(&cover))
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
