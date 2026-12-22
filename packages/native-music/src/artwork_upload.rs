//! Wire shape for metadata-only grants issued by Server and redeemed by Storage.
use serde::{Deserialize, Serialize};

pub const SIZE_LIMIT: u64 = 8 * 1024 * 1024;
pub const GRANT_TTL_MS: i64 = 60_000;
pub const SCOPE: &str = "artwork:override-upload";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UploadGrant {
    pub scope: String,
    pub node_id: String,
    pub generation: i64,
    pub entity_kind: String,
    pub entity_id: String,
    pub revision: i64,
    pub request_id: String,
    pub session_id: String,
    pub user_id: String,
    pub device_id: String,
    pub expires_at_ms: i64,
    pub digest: String,
    pub size_bytes: u64,
    pub disk_budget_bytes: u64,
}

pub fn valid_bytes(digest: &str, size: u64) -> bool {
    (1..=SIZE_LIMIT).contains(&size)
        && digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub const BACKGROUND_SOURCE_SCOPE: &str = "background:source-upload";
pub const BACKGROUND_RESULT_SCOPE: &str = "background:result-upload";
pub const BACKGROUND_READ_SCOPE: &str = "background:read";
pub const BACKGROUND_MAX_SIDE: i64 = 2048;
