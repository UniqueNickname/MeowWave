//! Sanitized measurements shared by the Storage worker and its coordinator.
use serde::{Deserialize, Serialize};

use crate::MusicProvider;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageOutcome {
    Success,
    Canceled,
    Disabled,
    Unsupported,
    Timeout,
    Mismatch,
    Unavailable,
    Authentication,
    LocalFailure,
}

impl StorageOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Canceled => "canceled",
            Self::Disabled => "disabled",
            Self::Unsupported => "unsupported",
            Self::Timeout => "timeout",
            Self::Mismatch => "mismatch",
            Self::Unavailable => "unavailable",
            Self::Authentication => "authentication",
            Self::LocalFailure => "local_failure",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StorageSample {
    pub provider: MusicProvider,
    pub outcome: StorageOutcome,
    pub elapsed_ms: u32,
}

pub const MAX_STORAGE_SAMPLE_MS: u32 = 15 * 60 * 1000;

/// Live progress is separate from completed provider measurements. The
/// coordinator only exposes it while the exact reporting lease is current.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageProgressStage {
    Searching,
    Downloading,
    Verifying,
    Transferring,
}

impl StorageProgressStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Searching => "searching",
            Self::Downloading => "downloading",
            Self::Verifying => "verifying",
            Self::Transferring => "transferring",
        }
    }
}
