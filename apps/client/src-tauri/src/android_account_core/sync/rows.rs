use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{AccountError, Result, MAX_ROWS};

#[derive(Deserialize)]
pub(super) struct Change {
    pub seq: u64,
    pub scope: String,
    pub kind: String,
    pub entity_id: Uuid,
    pub version: i64,
    pub action: String,
    pub payload: Option<Value>,
}

#[derive(Serialize)]
pub(super) struct Row {
    pub kind: String,
    pub key: String,
    pub version: i64,
    pub payload: Option<Value>,
    pub playlist_id: Option<Uuid>,
}

fn uuid(value: &Value) -> Result<Uuid> {
    value
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .filter(|id| !id.is_nil())
        .ok_or(AccountError::UNEXPECTED)
}

impl Row {
    pub fn from_change(change: Change, snapshot: bool) -> Result<Self> {
        if change.version < 1
            || change.entity_id.is_nil()
            || !matches!(
                (change.scope.as_str(), change.kind.as_str()),
                ("catalog", "recording" | "recording_redirect" | "release")
                    | (
                        "personal",
                        "playlist"
                            | "playlist_item"
                            | "like"
                            | "availability"
                            | "save_album"
                            | "follow_artist"
                    )
            )
            || (!snapshot && change.kind == "playlist_item")
        {
            return Err(AccountError::UNEXPECTED);
        }
        let mut key = change.entity_id.to_string();
        let mut playlist_id = None;
        let payload = match (change.action.as_str(), change.payload) {
            ("upsert", Some(value)) if value.is_object() => {
                match change.kind.as_str() {
                    "recording" => {
                        if uuid(&value["id"])? != change.entity_id {
                            return Err(AccountError::UNEXPECTED);
                        }
                    }
                    "recording_redirect" => {
                        uuid(&value["recording_id"])?;
                    }
                    "release" => {
                        let release = &value["release"];
                        let artists = release["artists"]
                            .as_array()
                            .ok_or(AccountError::UNEXPECTED)?;
                        let tracks = value["tracks"].as_array().ok_or(AccountError::UNEXPECTED)?;
                        if uuid(&release["id"])? != change.entity_id
                            || uuid(&release["group_id"]).is_err()
                            || release["title"]
                                .as_str()
                                .is_none_or(|title| title.trim().is_empty())
                            || artists.iter().any(|artist| {
                                uuid(&artist["id"]).is_err()
                                    || artist["name"]
                                        .as_str()
                                        .is_none_or(|name| name.trim().is_empty())
                            })
                            || tracks.len() > 500
                        {
                            return Err(AccountError::UNEXPECTED);
                        }
                        let mut positions = std::collections::HashSet::new();
                        for track in tracks {
                            let disc = track["disc"]
                                .as_u64()
                                .filter(|v| *v > 0)
                                .ok_or(AccountError::UNEXPECTED)?;
                            let position = track["position"]
                                .as_u64()
                                .filter(|v| *v > 0)
                                .ok_or(AccountError::UNEXPECTED)?;
                            if !positions.insert((disc, position))
                                || uuid(&track["recording_id"]).is_err()
                            {
                                return Err(AccountError::UNEXPECTED);
                            }
                        }
                    }
                    "playlist" => {
                        if uuid(&value["id"])? != change.entity_id
                            || value["revision"].as_i64() != Some(change.version)
                            || value["item_count"].as_u64().is_none_or(|n| n > MAX_ROWS)
                        {
                            return Err(AccountError::UNEXPECTED);
                        }
                    }
                    "playlist_item" => {
                        if uuid(&value["id"])? != change.entity_id
                            || value["position"].as_u64().is_none()
                        {
                            return Err(AccountError::UNEXPECTED);
                        }
                        playlist_id = Some(uuid(&value["playlist_id"])?);
                        uuid(&value["recording_id"])?;
                    }
                    "like" | "save_album" | "follow_artist" => {
                        if uuid(&value["entity_id"])? != change.entity_id
                            || value["version"].as_i64() != Some(change.version)
                            || value["active"].as_bool().is_none()
                            || value["changed_at"].as_str().is_none_or(str::is_empty)
                        {
                            return Err(AccountError::UNEXPECTED);
                        }
                    }
                    "availability" => {
                        if uuid(&value["recording_id"])? != change.entity_id
                            || value.as_object().is_none_or(|payload| payload.len() != 4)
                            || value["updated_at"].as_str().is_none_or(str::is_empty)
                            || !matches!(
                                value["state"].as_str(),
                                Some("available" | "missing" | "removed")
                            )
                        {
                            return Err(AccountError::UNEXPECTED);
                        }
                        key = format!("{}/{}", uuid(&value["device_id"])?, change.entity_id);
                    }
                    _ => return Err(AccountError::UNEXPECTED),
                }
                Some(value)
            }
            ("delete", None)
                if !snapshot
                    && matches!(
                        change.kind.as_str(),
                        "recording" | "recording_redirect" | "release" | "playlist"
                    ) =>
            {
                None
            }
            _ => return Err(AccountError::UNEXPECTED),
        };
        Ok(Self {
            kind: change.kind,
            key,
            version: change.version,
            payload,
            playlist_id,
        })
    }

    pub fn count_positions(&self) -> u64 {
        if self.kind == "playlist" {
            self.payload
                .as_ref()
                .and_then(|p| p["item_count"].as_u64())
                .unwrap_or(0)
        } else {
            0
        }
    }
}

pub(super) fn valid_cursor(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 4096
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
