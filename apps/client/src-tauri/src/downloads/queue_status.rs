//! Local pending rows and scoped live Storage telemetry.
use serde::Serialize;

#[derive(Serialize)]
#[cfg_attr(windows, derive(sqlx::FromRow))]
pub(crate) struct QueuedDownload {
    operation_id: String,
    recording_id: Option<String>,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    artwork_key: Option<String>,
    phase: String,
    error: Option<String>,
    source_key: Option<String>,
    discovery_id: Option<String>,
    duration_ms: Option<i64>,
    #[serde(skip)]
    #[cfg_attr(windows, sqlx(default))]
    storage_op_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(windows, sqlx(skip))]
    attempt: Option<super::models::DownloadAttempt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(windows, sqlx(skip))]
    progress_bytes: Option<u64>,
}

#[cfg(windows)]
impl QueuedDownload {
    pub(crate) fn storage_operation_id(&self) -> Option<&str> {
        self.storage_op_id.as_deref()
    }

    pub(crate) fn apply_storage_progress(
        &mut self,
        status: &crate::library::catalog::storage::ImprovementJob,
    ) {
        if status.status == "running" {
            if let (Some(provider), Some(stage)) = (status.provider, status.stage) {
                self.attempt =
                    Some(super::models::DownloadAttempt::StorageProvider { provider, stage });
                self.progress_bytes = status.bytes;
            }
        }
        // A foreground timeout never transforms a live server job into an error.
        if self.error.as_deref() == Some("DOWNLOAD_STORAGE_WAITING")
            && matches!(
                status.status.as_str(),
                "running" | "queued" | "retry" | "completed"
            )
        {
            self.error = None;
            self.phase = "queued".to_owned();
        }
    }
}
