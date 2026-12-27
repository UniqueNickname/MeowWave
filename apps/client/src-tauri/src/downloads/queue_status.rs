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
        self.attempt = None;
        self.progress_bytes = None;
        if status.status == "retry" && status.error_code.as_deref() == Some("WAITING_FOR_SOURCE") {
            self.phase = "waiting".to_owned();
            self.error = Some("DOWNLOAD_WAITING_FOR_SOURCE".to_owned());
            return;
        }
        if status.status == "running" {
            if let (Some(provider), Some(stage)) = (status.provider, status.stage) {
                self.attempt =
                    Some(super::models::DownloadAttempt::StorageProvider { provider, stage });
                self.progress_bytes = status.bytes;
            }
        }
        if self.error.as_deref().is_some_and(|code| {
            crate::library::local_audio::auto_download::waiting::server_replaced_error(code, status)
        }) || (self.phase == "waiting"
            && matches!(status.status.as_str(), "queued" | "running" | "completed"))
        {
            self.phase = "queued".to_owned();
            self.error = None;
        }
        // An authorization request must come from the scoped Server operation,
        // not an old local error or the candidate's metadata provider.
        if matches!(status.status.as_str(), "failed" | "retry") {
            match status.error_code.as_deref() {
                Some("MONOCHROME_AUTH_REQUIRED") => {
                    self.error = Some("MONOCHROME_AUTH_REQUIRED".to_owned());
                    self.phase = "retry".to_owned();
                }
                Some("AUTH_REQUIRED") => {
                    self.error = Some("EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED".to_owned());
                    self.phase = "retry".to_owned();
                }
                Some("SOURCE_UNAVAILABLE") if status.status == "failed" => {
                    self.error = Some("EXTERNAL_SOURCE_MISSING".to_owned());
                    self.phase = "retry".to_owned();
                }
                _ if self.error.as_deref() == Some("MONOCHROME_AUTH_REQUIRED") => {
                    self.error = Some("EXTERNAL_AUDIO_UNAVAILABLE".to_owned());
                }
                _ => {}
            }
        } else if self.error.as_deref() == Some("MONOCHROME_AUTH_REQUIRED") {
            self.error = None;
            self.phase = "queued".to_owned();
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::library::catalog::storage::ImprovementJob;

    #[test]
    fn scoped_job_status_preserves_only_current_monochrome_authentication() {
        let mut row = QueuedDownload {
            operation_id: "synthetic-operation".into(),
            recording_id: Some("synthetic-recording".into()),
            title: "Synthetic fixture".into(),
            artist: None,
            album: None,
            artwork_key: None,
            phase: "queued".into(),
            error: None,
            source_key: None,
            discovery_id: None,
            duration_ms: None,
            storage_op_id: Some("synthetic-server-operation".into()),
            attempt: None,
            progress_bytes: None,
        };
        let status = |status: &str, code: Option<&str>| ImprovementJob {
            status: status.into(),
            error_code: code.map(str::to_owned),
            provider: None,
            stage: None,
            bytes: None,
        };
        row.error = Some("DOWNLOAD_OWNER_CANCELED".into());
        row.apply_storage_progress(&status("retry", Some("NETWORK")));
        assert_eq!(row.error, None);
        assert_eq!(row.phase, "queued");
        row.apply_storage_progress(&status("retry", Some("MONOCHROME_AUTH_REQUIRED")));
        assert_eq!(row.error.as_deref(), Some("MONOCHROME_AUTH_REQUIRED"));
        assert_eq!(row.phase, "retry");
        row.apply_storage_progress(&status("running", None));
        assert_eq!(row.error, None);
        assert_eq!(row.phase, "queued");
        row.apply_storage_progress(&status("failed", Some("AUTH_REQUIRED")));
        assert_eq!(
            row.error.as_deref(),
            Some("EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED")
        );
        row.apply_storage_progress(&status("retry", Some("MONOCHROME_AUTH_REQUIRED")));
        row.apply_storage_progress(&status("failed", Some("SOURCE_UNAVAILABLE")));
        assert_eq!(row.error.as_deref(), Some("EXTERNAL_SOURCE_MISSING"));
        row.apply_storage_progress(&status("retry", Some("WAITING_FOR_SOURCE")));
        assert_eq!(row.phase, "waiting");
        assert_eq!(row.error.as_deref(), Some("DOWNLOAD_WAITING_FOR_SOURCE"));
        row.apply_storage_progress(&status("completed", None));
        assert_eq!(row.phase, "queued");
        assert_eq!(row.error, None);
    }
}
