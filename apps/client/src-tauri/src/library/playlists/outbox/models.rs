use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{AuthError, Report, Uuid};

#[derive(sqlx::FromRow)]
pub(super) struct PendingEdit {
    pub(super) local_seq: i64,
    pub(super) op_id: String,
    #[sqlx(rename = "entity_id")]
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) payload: String,
    pub(super) base_version: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TitlePayload {
    pub(super) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) description: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::library) struct MetadataPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::library) title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::library) description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(in crate::library) cover: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum ItemEdit {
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

pub(super) const BATCH_LIMIT: i64 = 100;
pub(super) const REQUEST_LIMIT: usize = 512 * 1024;
pub(super) const LISTENING_PAYLOAD_LIMIT: i64 = REQUEST_LIMIT as i64 - 1024;
pub(super) const RESPONSE_LIMIT: usize = 512 * 1024;

impl PendingEdit {
    pub(super) fn request(&self) -> Result<Value, AuthError> {
        let parse = |value| Uuid::parse_str(value).map_err(|_| AuthError::SyncStorageUnavailable);
        let (id, payload) = match self.kind.as_str() {
            "like" | "save_album" | "follow_artist" => (
                parse(&self.id)?,
                json!(
                    serde_json::from_str::<crate::library::likes::DesiredLike>(&self.payload)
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

    pub(super) fn scoped_entity_id(&self) -> Result<Uuid, AuthError> {
        self.id
            .split_once('/')
            .and_then(|(_, entity)| Uuid::parse_str(entity).ok())
            .ok_or(AuthError::SyncStorageUnavailable)
    }
}

#[derive(Deserialize)]
pub(super) struct BatchReply {
    pub(super) receipts: Vec<Receipt>,
}

#[derive(Deserialize)]
pub(super) struct Receipt {
    pub(super) op_id: Uuid,
    pub(super) status: ReceiptStatus,
    pub(super) version: Option<i64>,
    pub(super) current: Option<serde_json::Map<String, Value>>,
    pub(super) code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ReceiptStatus {
    Applied,
    Duplicate,
    Conflict,
    Rejected,
    Blocked,
}
