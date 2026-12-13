//! Read-only, profile-scoped activity of the existing analysis worker.
use std::path::PathBuf;

use uuid::Uuid;

use super::{AuthClient, LocalAudioProfile, Scope};
use crate::{
    audio::AudioError,
    downloads::{AnalysisStatus, AnalysisTrack},
};

#[derive(Default)]
pub(crate) struct Activity {
    current: Option<Current>,
}

struct Current {
    path: PathBuf,
    device: Uuid,
    model_key: Option<String>,
    phase: &'static str,
    recording_id: Option<Uuid>,
}

impl Current {
    fn matches(&self, scope: &Scope) -> bool {
        self.path == scope.path && self.device == scope.device
    }
}

impl Activity {
    pub(super) fn begin(&mut self, scope: &Scope) {
        let model_key = self
            .current
            .take()
            .filter(|old| old.matches(scope))
            .and_then(|old| old.model_key);
        self.current = Some(Current {
            path: scope.path.clone(),
            device: scope.device,
            model_key,
            phase: "checking",
            recording_id: None,
        });
    }

    pub(super) fn phase(&mut self, phase: &'static str) {
        if let Some(current) = &mut self.current {
            current.phase = phase;
        }
    }

    pub(super) fn model(&mut self, key: Option<String>) {
        if let Some(current) = &mut self.current {
            current.model_key = key;
        }
    }

    pub(super) fn recording(&mut self, id: Uuid) {
        if let Some(current) = &mut self.current {
            current.recording_id = Some(id);
            current.phase = "verifying";
        }
    }
}

pub(super) fn phase(auth: &AuthClient, phase: &'static str) {
    auth.analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .phase(phase);
}

pub(crate) async fn read(auth: &AuthClient) -> Result<AnalysisStatus, AudioError> {
    let scope = Scope::read(auth)
        .await
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let (phase, model, recording_id) = {
        let activity = auth
            .analysis_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        activity
            .current
            .as_ref()
            .filter(|current| current.matches(&scope))
            .map_or(("checking", None, None), |current| {
                (current.phase, current.model_key.clone(), current.recording_id)
            })
    };
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    let device = scope.device.to_string();
    let (total, complete, retry): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(CASE WHEN j.complete=1 THEN 1 ELSE 0 END),0),
            coalesce(sum(CASE WHEN j.complete=0 AND j.retry_after>unixepoch()
                AND a.recording_id<>coalesce(?3,'') THEN 1 ELSE 0 END),0)
         FROM managed_audio a LEFT JOIN local_embedding_analysis j
            ON j.device_id=?1 AND j.model_key=?2 AND j.recording_id=a.recording_id
            AND j.asset_id=a.asset_id",
    )
    .bind(&device)
    .bind(&model)
    .bind(
        recording_id
            .filter(|_| matches!(phase, "verifying" | "claiming" | "analyzing" | "publishing"))
            .map(|id| id.to_string()),
    )
    .fetch_one(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let tracks: Vec<AnalysisTrack> = sqlx::query_as(
        "SELECT a.recording_id, CASE WHEN j.complete=1 THEN 'complete'
            WHEN j.retry_after>unixepoch() THEN 'retry' ELSE 'queued' END AS phase
         FROM managed_audio a LEFT JOIN local_embedding_analysis j
            ON j.device_id=?1 AND j.model_key=?2 AND j.recording_id=a.recording_id
            AND j.asset_id=a.asset_id
         ORDER BY CASE WHEN a.recording_id=?3 THEN 0 WHEN j.complete=1 THEN 3
            WHEN j.retry_after>unixepoch() THEN 2 ELSE 1 END,
            a.saved_at DESC, a.recording_id LIMIT 40",
    )
    .bind(&device)
    .bind(&model)
    .bind(recording_id.map(|id| id.to_string()))
    .fetch_all(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    Ok(AnalysisStatus {
        phase,
        recording_id,
        total,
        complete,
        retry,
        model_known: model.is_some(),
        tracks,
    })
}
