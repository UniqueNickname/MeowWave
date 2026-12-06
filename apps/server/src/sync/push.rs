use std::collections::HashSet;

use axum::{extract::rejection::JsonRejection, http::StatusCode};
use sha2::{Digest, Sha256};
use sqlx::Connection;
use uuid::Uuid;

use super::availability::{self, Availability, Outcome};
use super::listening;
use super::*;
use crate::{
    auth::{now_ms, preferences, ActiveAccount},
    collection::{self, Collection, SavedOutcome, SavedState},
    playlists::{
        apply_create, apply_delete, apply_edit, apply_item, apply_like, get_playlist,
        ItemOperation, LikeOutcome, LikeState, Playlist, PlaylistInput, PlaylistPatch, SetSaved,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    operations: Vec<Operation>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operation {
    op_id: Uuid,
    local_seq: i64,
    kind: String,
    entity_id: Uuid,
    base_version: Option<i64>,
    #[serde(default)]
    depends_on: Vec<Uuid>,
    payload: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum ItemEdit {
    Insert {
        item_id: Uuid,
        recording_id: Uuid,
        after_item_id: Option<Uuid>,
    },
    Move {
        item_id: Uuid,
        after_item_id: Option<Uuid>,
    },
    Remove {
        item_id: Uuid,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesiredState {
    active: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaylistCreatePayload {
    title: String,
    description: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Applied,
    Duplicate,
    Conflict,
    Rejected,
    Blocked,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    op_id: Uuid,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<Current>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Current {
    Playlist(Playlist),
    Like(LikeState),
    Availability(Availability),
    Preferences(preferences::Preferences),
    Saved(SavedState),
}

impl Receipt {
    fn new(op_id: Uuid, status: Status, code: Option<&str>, current: Option<Current>) -> Self {
        Self {
            op_id,
            status,
            code: code.map(str::to_owned),
            version: current.as_ref().and_then(|current| match current {
                Current::Playlist(playlist) => Some(playlist.revision),
                Current::Like(like) => Some(like.version),
                Current::Availability(_) => None,
                Current::Preferences(preferences) => Some(preferences.version),
                Current::Saved(saved) => Some(saved.version),
            }),
            current,
        }
    }

    fn succeeded(&self) -> bool {
        matches!(self.status, Status::Applied | Status::Duplicate)
    }
}

pub(super) async fn push(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    input: Result<Json<Batch>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(batch) = input.map_err(|_| AuthFailure::Validation)?;
    let mut remaining = HashSet::new();
    let mut last_seq = 0;
    if batch.operations.len() > 100 {
        return Err(AuthFailure::Validation);
    }
    for op in &batch.operations {
        if op.local_seq <= last_seq || op.depends_on.len() > 100 || !remaining.insert(op.op_id) {
            return Err(AuthFailure::Validation);
        }
        last_seq = op.local_seq;
    }
    let account = require_active(&sync.database, &headers).await?;
    let mut failed = HashSet::new();
    let mut receipts = Vec::with_capacity(batch.operations.len());
    for op in batch.operations {
        let blocked = op
            .depends_on
            .iter()
            .any(|id| remaining.contains(id) || failed.contains(id));
        remaining.remove(&op.op_id);
        let mut transaction = sync.database.begin_with("BEGIN IMMEDIATE").await?;
        let active = require_active(&mut *transaction, &headers).await?;
        if active.user_id != account.user_id || active.device_id != account.device_id {
            return Err(AuthFailure::Expired);
        }
        let receipt = process(&mut transaction, &account, op, blocked).await?;
        transaction.commit().await?;
        if !receipt.succeeded() {
            failed.insert(receipt.op_id);
        }
        receipts.push(receipt);
    }
    Ok((
        StatusCode::OK,
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"receipts":receipts})),
    )
        .into_response())
}

async fn process(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    blocked: bool,
) -> Result<Receipt, AuthFailure> {
    let request_id = op.op_id.to_string();
    let digest = Sha256::digest(serde_json::to_vec(&op).map_err(|_| AuthFailure::Unavailable)?);
    let previous: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, result FROM operation_receipts WHERE user_id = ? AND device_id = ? AND op_id = ?",
    ).bind(&account.user_id).bind(&account.device_id).bind(&request_id)
        .fetch_optional(&mut *database).await?;
    if let Some((saved, result)) = previous {
        if saved != digest.as_slice() {
            return Ok(Receipt::new(
                op.op_id,
                Status::Rejected,
                Some("IDEMPOTENCY_MISMATCH"),
                None,
            ));
        }
        let mut receipt: Receipt =
            serde_json::from_str(&result).map_err(|_| AuthFailure::Unavailable)?;
        // A prior server may have recorded the operation before it supported its kind.
        let now_supported = matches!(
            op.kind.as_str(),
            "listening_event" | "preferences" | "save_album" | "follow_artist"
        ) && receipt.status == Status::Rejected
            && receipt.code.as_deref() == Some("SYNC_OPERATION_UNSUPPORTED");
        if receipt.status != Status::Blocked && !now_supported {
            if receipt.succeeded() {
                receipt.status = Status::Duplicate;
            }
            return Ok(receipt);
        }
    }
    let local_seq = op.local_seq;
    let receipt = if blocked || !dependencies_succeeded(database, account, &op).await? {
        Receipt::new(
            op.op_id,
            Status::Blocked,
            Some("SYNC_DEPENDENCY_FAILED"),
            None,
        )
    } else {
        apply(database, account, op, &request_id).await?
    };
    let body = serde_json::to_string(&receipt).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO operation_receipts (user_id, device_id, op_id, local_seq, digest, result, succeeded, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, device_id, op_id) DO UPDATE SET result = excluded.result, succeeded = excluded.succeeded",
    ).bind(&account.user_id).bind(&account.device_id).bind(request_id).bind(local_seq)
        .bind(digest.as_slice()).bind(body).bind(receipt.succeeded())
        .bind(now_ms().ok_or(AuthFailure::Unavailable)?).execute(database).await?;
    Ok(receipt)
}

async fn dependencies_succeeded(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: &Operation,
) -> Result<bool, AuthFailure> {
    for dependency in &op.depends_on {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM operation_receipts
                           WHERE user_id = ? AND device_id = ? AND op_id = ? AND local_seq < ? AND succeeded = 1)",
        ).bind(&account.user_id).bind(&account.device_id).bind(dependency.to_string()).bind(op.local_seq)
            .fetch_one(&mut *database).await?;
        if !exists {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    if op.kind == "like" {
        return apply_like_operation(database, account, op, request_id).await;
    }
    if matches!(op.kind.as_str(), "save_album" | "follow_artist") {
        return apply_saved_operation(database, account, op, request_id).await;
    }
    if op.kind == "availability" {
        return apply_availability_operation(database, account, op).await;
    }
    if op.kind == "listening_event" {
        return apply_listening_operation(database, account, op).await;
    }
    if op.kind == "preferences" {
        return apply_preferences_operation(database, account, op).await;
    }
    if op.kind == "playlist_create" {
        return apply_create_operation(database, account, op, request_id).await;
    }
    if op.kind == "playlist_delete" {
        return apply_delete_operation(database, account, op).await;
    }
    if op.kind == "playlist_edit" {
        let id = op.entity_id.to_string();
        let result = match (
            op.base_version,
            serde_json::from_value::<PlaylistPatch>(Value::Object(op.payload)),
        ) {
            (Some(version), Ok(patch)) => apply_edit(database, account, &id, version, patch).await,
            _ => Err(AuthFailure::Validation),
        };
        return playlist_receipt(database, account, op.op_id, &id, result).await;
    }
    if op.kind != "playlist_item" {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("SYNC_OPERATION_UNSUPPORTED"),
            None,
        ));
    }
    let (Some(version), Ok(edit)) = (
        op.base_version,
        serde_json::from_value::<ItemEdit>(Value::Object(op.payload)),
    ) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let input = match edit {
        ItemEdit::Insert {
            item_id,
            recording_id,
            after_item_id,
        } => ItemOperation::synced_insertion(version, item_id, recording_id, after_item_id),
        ItemEdit::Move {
            item_id,
            after_item_id,
        } => ItemOperation::movement(version, item_id, after_item_id),
        ItemEdit::Remove { item_id } => ItemOperation::removal(version, item_id),
    };
    let id = op.entity_id.to_string();
    // Roll back any order key renumbering if the edit fails.
    let mut edit = database.begin().await?;
    let result = apply_item(&mut edit, account, &id, request_id, input).await;
    if result.is_ok() {
        edit.commit().await?;
    } else {
        edit.rollback().await?;
    }
    playlist_receipt(database, account, op.op_id, &id, result).await
}

async fn apply_preferences_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let patch = preferences::Patch::for_sync(op.base_version, op.payload);
    let (Ok(patch), true) = (patch, op.entity_id.to_string() == account.user_id) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let (preferences, outcome) = preferences::apply(database, &account.user_id, patch).await?;
    let (status, code) = match outcome {
        preferences::Outcome::Applied => (Status::Applied, None),
        preferences::Outcome::Duplicate => (Status::Duplicate, None),
        preferences::Outcome::Conflict => (Status::Conflict, Some("SYNC_CONFLICT")),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        Some(Current::Preferences(preferences)),
    ))
}

async fn apply_listening_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value::<listening::Event>(Value::Object(op.payload)) {
        Ok(event) if event.event_id == op.entity_id && op.base_version.unwrap_or(0) == 0 => {
            listening::apply(database, account, event).await
        }
        _ => Err(AuthFailure::Validation),
    };
    let (status, code) = match result {
        Ok(false) => (Status::Applied, None),
        Ok(true) => (Status::Duplicate, None),
        Err(AuthFailure::SyncConflict) => (Status::Conflict, Some("SYNC_CONFLICT")),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH")),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND")),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED")),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(op.op_id, status, code, None))
}

async fn apply_delete_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let id = op.entity_id.to_string();
    let result = match op.base_version {
        Some(version) if version >= 0 && op.payload.is_empty() => {
            apply_delete(database, account, &id, version).await
        }
        _ => Err(AuthFailure::Validation),
    };
    match result {
        Ok((version, duplicate)) => Ok(Receipt {
            op_id: op.op_id,
            status: if duplicate {
                Status::Duplicate
            } else {
                Status::Applied
            },
            version: Some(version),
            code: None,
            current: None,
        }),
        Err(error) => playlist_receipt(database, account, op.op_id, &id, Err(error)).await,
    }
}

async fn playlist_receipt(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op_id: Uuid,
    id: &str,
    result: Result<(Playlist, bool), AuthFailure>,
) -> Result<Receipt, AuthFailure> {
    let (status, code, current) = match result {
        Ok((playlist, duplicate)) => (
            if duplicate {
                Status::Duplicate
            } else {
                Status::Applied
            },
            None,
            Some(playlist),
        ),
        Err(AuthFailure::SyncConflict) => (
            Status::Conflict,
            Some("SYNC_CONFLICT"),
            get_playlist(database, &account.user_id, id).await?,
        ),
        Err(AuthFailure::PlaylistNotFound) => (Status::Rejected, Some("PLAYLIST_NOT_FOUND"), None),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op_id,
        status,
        code,
        current.map(Current::Playlist),
    ))
}

async fn apply_create_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value::<PlaylistCreatePayload>(Value::Object(op.payload)) {
        Ok(payload) if op.base_version.unwrap_or(0) == 0 => {
            let input = PlaylistInput {
                id: op.entity_id,
                title: payload.title,
                description: payload.description,
            };
            match input.validate() {
                Ok(()) => apply_create(database, account, request_id, input).await,
                Err(error) => Err(error),
            }
        }
        _ => Err(AuthFailure::Validation),
    };
    playlist_receipt(
        database,
        account,
        op.op_id,
        &op.entity_id.to_string(),
        result,
    )
    .await
}

async fn apply_availability_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
) -> Result<Receipt, AuthFailure> {
    let result = match serde_json::from_value(Value::Object(op.payload)) {
        Ok(report) => {
            availability::apply(
                database,
                account,
                &op.entity_id.to_string(),
                op.base_version.unwrap_or(0),
                report,
            )
            .await
        }
        Err(_) => Err(AuthFailure::Validation),
    };
    let (status, version, code, current) = match result {
        Ok(Outcome::Applied(version, current)) => {
            (Status::Applied, Some(version), None, Some(current))
        }
        Ok(Outcome::Duplicate(version, current)) => {
            (Status::Duplicate, Some(version), None, Some(current))
        }
        Ok(Outcome::Conflict(version, current)) => (
            Status::Conflict,
            Some(version),
            Some("SYNC_CONFLICT"),
            current,
        ),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, None, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, None, Some("VALIDATION_FAILED"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt {
        op_id: op.op_id,
        status,
        version,
        code: code.map(str::to_owned),
        current: current.map(Current::Availability),
    })
}

async fn apply_like_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let (Some(base_version), Ok(DesiredState { active })) = (
        op.base_version,
        serde_json::from_value(Value::Object(op.payload)),
    ) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let result = apply_like(
        database,
        account,
        &op.entity_id.to_string(),
        request_id,
        SetSaved {
            active,
            base_version,
        },
    )
    .await;
    let (status, code, current) = match result {
        Ok(LikeOutcome::Applied(like)) => (Status::Applied, None, Some(like)),
        Ok(LikeOutcome::Duplicate(like)) => (Status::Duplicate, None, Some(like)),
        Ok(LikeOutcome::Conflict(like)) => (Status::Conflict, Some("SYNC_CONFLICT"), Some(like)),
        Err(AuthFailure::TrackNotFound) => (Status::Rejected, Some("TRACK_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        current.map(Current::Like),
    ))
}

async fn apply_saved_operation(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    op: Operation,
    request_id: &str,
) -> Result<Receipt, AuthFailure> {
    let (Some(base_version), Ok(DesiredState { active }), Some(collection)) = (
        op.base_version,
        serde_json::from_value(Value::Object(op.payload.clone())),
        match op.kind.as_str() {
            "save_album" => Some(Collection::Album),
            "follow_artist" => Some(Collection::Artist),
            _ => None,
        },
    ) else {
        return Ok(Receipt::new(
            op.op_id,
            Status::Rejected,
            Some("VALIDATION_FAILED"),
            None,
        ));
    };
    let result = collection::apply(
        database,
        account,
        collection,
        &op.entity_id.to_string(),
        request_id,
        SetSaved {
            active,
            base_version,
        },
    )
    .await;
    let (status, code, current) = match result {
        Ok(SavedOutcome::Applied(saved)) => (Status::Applied, None, Some(saved)),
        Ok(SavedOutcome::Duplicate(saved)) => (Status::Duplicate, None, Some(saved)),
        Ok(SavedOutcome::Conflict(saved)) => (Status::Conflict, Some("SYNC_CONFLICT"), Some(saved)),
        Err(AuthFailure::ReleaseNotFound) => (Status::Rejected, Some("RELEASE_NOT_FOUND"), None),
        Err(AuthFailure::ArtistNotFound) => (Status::Rejected, Some("ARTIST_NOT_FOUND"), None),
        Err(AuthFailure::Validation) => (Status::Rejected, Some("VALIDATION_FAILED"), None),
        Err(AuthFailure::Conflict) => (Status::Rejected, Some("IDEMPOTENCY_MISMATCH"), None),
        Err(error) => return Err(error),
    };
    Ok(Receipt::new(
        op.op_id,
        status,
        code,
        current.map(Current::Saved),
    ))
}
