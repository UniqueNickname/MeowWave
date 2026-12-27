use serde::Serialize;
use uuid::Uuid;

use crate::audio::AudioError;
use meowwave_native_music::provider_registry::ProviderId;

use super::file_details::FileDetails;
use meowwave_native_music::{source_statistics::StorageProgressStage, MusicProvider};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Phase {
    Resolving,
    Waiting,
    // The local wait expired, but the durable Server job continues. This
    // releases the active local slot without representing a failure.
    #[serde(rename = "waiting")]
    Deferred,
    Downloading,
    Verifying,
    Committing,
    Ready,
    Canceled,
    Failed,
}

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum DownloadAttempt {
    Provider {
        provider: ProviderId,
    },
    StorageProvider {
        provider: MusicProvider,
        stage: StorageProgressStage,
    },
    Storage,
    LocalImport,
}

#[derive(Clone, Serialize)]
pub(crate) struct DownloadStatus {
    pub(super) recording_id: Uuid,
    pub(super) phase: Phase,
    pub(super) bytes: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) deferred: bool,
    pub(super) error: Option<AudioError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) attempt: Option<DownloadAttempt>,
}

#[derive(Serialize)]
pub(crate) struct DownloadItem {
    pub(super) recording_id: String,
    pub(super) asset_id: String,
    pub(super) content_id: Uuid,
    pub(super) title: String,
    pub(super) size_bytes: i64,
    pub(super) duration_ms: i64,
    pub(super) saved_at: i64,
    pub(super) artist: Option<String>,
    pub(super) version_kind: Option<String>,
    pub(super) album: Option<String>,
    pub(super) artwork_key: Option<String>,
    pub(super) artist_artwork_url: Option<String>,
    pub(super) recovery_query: Option<String>,
    pub(super) identity_keys: Vec<String>,
    pub(super) discovery_track_id: Option<String>,
    pub(super) discovery_artist_id: Option<String>,
    pub(super) discovery_album_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) file_details: Option<FileDetails>,
}

#[derive(Serialize)]
pub(crate) struct DownloadInventorySnapshot {
    pub(super) revision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) items: Option<Vec<DownloadItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) unavailable_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) preview_total: Option<i64>,
}

#[derive(Serialize)]
#[cfg_attr(windows, derive(sqlx::FromRow))]
pub(crate) struct AnalysisTrack {
    pub recording_id: String,
    pub phase: String,
}

#[derive(Serialize)]
pub(crate) struct AnalysisStatus {
    pub phase: &'static str,
    pub recording_id: Option<Uuid>,
    pub total: i64,
    pub complete: i64,
    pub retry: i64,
    pub model_known: bool,
    pub parallelism: u8,
    pub active_count: u8,
    pub analyzing_count: u8,
    pub server_limit: Option<u8>,
    pub timing_samples: i64,
    pub average_analysis_ms: Option<i64>,
    pub estimated_remaining_ms: Option<i64>,
    pub tracks: Vec<AnalysisTrack>,
}
