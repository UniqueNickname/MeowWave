//! Read-only, profile-scoped activity of the existing analysis worker.
use std::path::PathBuf;

use uuid::Uuid;

use super::{timing, AuthClient, LocalAudioProfile, Scope};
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
                (
                    current.phase,
                    current.model_key.clone(),
                    current.recording_id,
                )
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
    let (timing_samples, average_analysis_ms) = match model.as_deref() {
        Some(key) => timing::read(&mut profile.database, &device, key)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
        None => (0, None),
    };
    let estimated_remaining_ms = timing::estimate(phase, total - complete, average_analysis_ms);
    Ok(AnalysisStatus {
        phase,
        recording_id,
        total,
        complete,
        retry,
        model_known: model.is_some(),
        timing_samples,
        average_analysis_ms,
        estimated_remaining_ms: model.as_ref().and(estimated_remaining_ms),
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_does_not_carry_model_or_track_between_profiles() {
        let first = Scope {
            path: PathBuf::from("first"),
            device: Uuid::new_v4(),
        };
        let other = Scope {
            path: PathBuf::from("other"),
            device: first.device,
        };
        let mut activity = Activity::default();
        activity.begin(&first);
        activity.model(Some("model".into()));
        activity.recording(Uuid::new_v4());
        activity.phase("analyzing");
        assert!(!activity.current.as_ref().unwrap().matches(&other));
        activity.begin(&first);
        let same = activity.current.as_ref().unwrap();
        assert_eq!(same.model_key.as_deref(), Some("model"));
        assert_eq!(same.recording_id, None);
        activity.begin(&other);
        let new = activity.current.as_ref().unwrap();
        assert_eq!(new.model_key, None);
        assert_eq!(new.recording_id, None);
        assert_eq!(new.phase, "checking");
    }
}
