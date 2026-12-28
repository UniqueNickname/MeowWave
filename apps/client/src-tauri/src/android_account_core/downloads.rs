//! Typed offline-download operations. The WebView never supplies a device id,
//! server address, Storage URL, path, digest, or bearer.
use super::{playback::PlaybackProfile, AccountCore, AccountError, AccountIo, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
pub(crate) mod sources;
use sources::{AudioSource, SourceRequestReply, SourceStatusReply};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DownloadControl {
    Read {
        offset: u32,
        limit: u32,
    },
    Enqueue {
        recording_id: Uuid,
        allow_metered: bool,
    },
    EnqueuePlaylist {
        playlist_id: Uuid,
        allow_metered: bool,
    },
    EnqueueRelease {
        release_id: Uuid,
        #[serde(skip_serializing_if = "Option::is_none")]
        recording_ids: Option<Vec<Uuid>>,
        allow_metered: bool,
    },
    CancelAll,
    Cancel {
        recording_id: Uuid,
    },
    Upgrade {
        recording_id: Uuid,
        allow_metered: bool,
    },
    CancelUpgrade {
        recording_id: Uuid,
    },
    Retry {
        recording_id: Uuid,
        allow_metered: bool,
    },
    Remove {
        recording_id: Uuid,
    },
    SourcePolicy,
    ConfigureSources {
        inherit_server: bool,
        order: Vec<AudioSource>,
        enabled: Vec<AudioSource>,
    },
    Configure {
        auto_liked: bool,
        wifi_only: bool,
        auto_cleanup: bool,
        quota_bytes: u64,
    },
}

impl DownloadControl {
    pub(crate) fn validate(&self) -> Result<()> {
        if let Self::EnqueueRelease {
            release_id,
            recording_ids: Some(ids),
            ..
        } = self
        {
            if release_id.is_nil()
                || ids.is_empty()
                || ids.len() > 1000
                || ids.iter().any(Uuid::is_nil)
            {
                return Err(AccountError("VALIDATION_FAILED"));
            }
        }
        if let Self::ConfigureSources { order, enabled, .. } = self {
            AudioSource::validate(order)?;
            AudioSource::validate(enabled)?;
            if order.len() != 7 || enabled.iter().any(|source| !order.contains(source)) {
                return Err(AccountError("VALIDATION_FAILED"));
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DownloadWork {
    Reconcile {
        metered: bool,
    },
    ArtworkClaim,
    CleanupClaim,
    Claim {
        metered: bool,
    },
    AcquisitionCheck {
        recording_id: Uuid,
        attempt: Uuid,
        metered: bool,
    },
    AcquisitionAccepted {
        recording_id: Uuid,
        attempt: Uuid,
        diagnostics: SourceRequestReply,
    },
    AcquisitionStatus {
        recording_id: Uuid,
        attempt: Uuid,
        diagnostics: SourceStatusReply,
    },
    Prepare {
        recording_id: Uuid,
        attempt: Uuid,
        digest: String,
        size: u64,
        mime: String,
        duration: Option<i64>,
    },
    Progress {
        recording_id: Uuid,
        attempt: Uuid,
        bytes: u64,
    },
    Complete {
        recording_id: Uuid,
        attempt: Uuid,
    },
    Failed {
        recording_id: Uuid,
        attempt: Uuid,
        code: String,
        retryable: bool,
    },
    WaitingWifi {
        recording_id: Uuid,
        attempt: Uuid,
    },
    Waiting {
        recording_id: Uuid,
        attempt: Uuid,
    },
    Removed {
        recording_id: Uuid,
        attempt: Uuid,
    },
    Reset {
        recording_id: Uuid,
        attempt: Uuid,
    },
    Corrupt {
        recording_id: Uuid,
    },
}

impl<I: AccountIo> AccountCore<'_, I> {
    pub(crate) fn download_identity(&self) -> Result<(PlaybackProfile, Uuid)> {
        let (file, _) = self.load()?;
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if !session.can_read_offline() {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let profile = PlaybackProfile::new(session.server, session.user.id);
        Ok((profile, session.device))
    }
}
