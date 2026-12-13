//! Profile-scoped activity of the rolling analysis pool.
use std::{collections::HashSet, path::PathBuf, time::Instant};

use uuid::Uuid;

use super::{settings, timing, AuthClient, LocalAudioProfile, Scope};
use crate::{
    audio::AudioError,
    downloads::{AnalysisStatus, AnalysisTrack},
};

#[derive(Default)]
pub(crate) struct Activity {
    current: Option<Current>,
}

#[derive(Clone)]
struct Track {
    id: Uuid,
    phase: &'static str,
}

impl Track {
    fn active(&self) -> bool {
        matches!(
            self.phase,
            "verifying"
                | "claiming"
                | "analyzing"
                | "publishing"
                | "waiting_capacity"
                | "rate_limited"
        )
    }
}

struct Current {
    path: PathBuf,
    device: Uuid,
    model_key: Option<String>,
    phase: &'static str,
    slots: [Option<Track>; settings::MAX_PARALLELISM as usize],
    claims: HashSet<Uuid>,
    parallelism: u8,
    server_limit: Option<u8>,
    flow_started: Instant,
}

impl Current {
    fn matches(&self, scope: &Scope) -> bool {
        self.path == scope.path && self.device == scope.device
    }

    fn effective_limit(&self) -> u8 {
        self.parallelism
            .min(self.server_limit.unwrap_or(settings::MAX_PARALLELISM))
    }
}

impl Activity {
    pub(super) fn begin(&mut self, scope: &Scope, parallelism: u8) {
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
            slots: Default::default(),
            claims: HashSet::new(),
            parallelism,
            server_limit: None,
            flow_started: Instant::now(),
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

    pub(super) fn recording(&mut self, slot: usize, id: Uuid) {
        if let Some(current) = &mut self.current {
            current.slots[slot] = Some(Track {
                id,
                phase: "verifying",
            });
        }
    }

    pub(super) fn slot_phase(&mut self, slot: usize, phase: &'static str) {
        if let Some(track) = self
            .current
            .as_mut()
            .and_then(|current| current.slots[slot].as_mut())
        {
            track.phase = phase;
        }
    }

    pub(super) fn reserved(&self) -> String {
        let ids: Vec<_> = self
            .current
            .iter()
            .flat_map(|current| current.slots.iter().flatten().map(|track| track.id))
            .collect();
        serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into())
    }

    pub(super) fn clear_slot(&mut self, slot: usize) {
        if let Some(current) = &mut self.current {
            current.slots[slot] = None;
        }
    }

    pub(super) fn server_limit(&mut self, value: Option<u8>) {
        if let Some(current) = &mut self.current {
            current.server_limit = value;
        }
    }

    pub(super) fn effective_limit(&self, scope: &Scope) -> Option<u8> {
        self.current
            .as_ref()
            .filter(|current| current.matches(scope))
            .map(Current::effective_limit)
    }

    pub(super) fn set_limit(&mut self, scope: &Scope, value: u8) {
        if let Some(current) = self
            .current
            .as_mut()
            .filter(|current| current.matches(scope) && current.parallelism != value)
        {
            current.parallelism = value;
            current.flow_started = Instant::now();
        }
    }

    pub(super) fn flow_elapsed(&mut self, scope: &Scope, parallelism: u8) -> Option<i64> {
        let current = self
            .current
            .as_mut()
            .filter(|current| current.matches(scope) && current.effective_limit() == parallelism)?;
        let now = Instant::now();
        let elapsed = now.duration_since(current.flow_started).as_millis().max(1) as i64;
        current.flow_started = now;
        Some(elapsed)
    }

    pub(super) fn release_claim(&mut self, id: Uuid) {
        if let Some(current) = &mut self.current {
            current.claims.remove(&id);
        }
    }

    pub(super) fn claim(&mut self, id: Uuid) -> bool {
        self.current
            .as_mut()
            .is_some_and(|current| current.claims.insert(id))
    }
}

pub(super) fn phase(auth: &AuthClient, phase: &'static str) {
    auth.analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .phase(phase);
}

pub(super) fn slot_phase(auth: &AuthClient, slot: usize, phase: &'static str) {
    auth.analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .slot_phase(slot, phase);
}

pub(crate) async fn read(auth: &AuthClient) -> Result<AnalysisStatus, AudioError> {
    let scope = Scope::read(auth)
        .await
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let (phase, model, slots, pool_parallelism, server_limit) = {
        let activity = auth
            .analysis_activity
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        activity
            .current
            .as_ref()
            .filter(|current| current.matches(&scope))
            .map_or(("checking", None, Vec::new(), 1, None), |current| {
                (
                    current.phase,
                    current.model_key.clone(),
                    current.slots.iter().flatten().cloned().collect::<Vec<_>>(),
                    current.effective_limit(),
                    current.server_limit,
                )
            })
    };
    let active: Vec<_> = slots.iter().filter(|track| track.active()).collect();
    let phase = active
        .iter()
        .find(|track| track.phase == "analyzing")
        .or_else(|| active.first())
        .map_or(phase, |track| track.phase);
    let recording_id = active
        .first()
        .copied()
        .or_else(|| slots.first())
        .map(|track| track.id);
    let active_ids = serde_json::to_string(&active.iter().map(|t| t.id).collect::<Vec<_>>())
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    if profile.device != scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let parallelism = settings::read(&mut profile.database, scope.device)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let device = scope.device.to_string();
    let (total, complete, retry): (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(CASE WHEN j.complete=1 THEN 1 ELSE 0 END),0),
            coalesce(sum(CASE WHEN j.complete=0 AND j.retry_after>unixepoch()
                AND a.recording_id NOT IN (SELECT value FROM json_each(?3)) THEN 1 ELSE 0 END),0)
         FROM managed_audio a LEFT JOIN local_embedding_analysis j
            ON j.device_id=?1 AND j.model_key=?2 AND j.recording_id=a.recording_id
            AND j.asset_id=a.asset_id",
    )
    .bind(&device)
    .bind(&model)
    .bind(&active_ids)
    .fetch_one(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let mut tracks: Vec<AnalysisTrack> = sqlx::query_as(
        "SELECT a.recording_id, CASE WHEN j.complete=1 THEN 'complete'
            WHEN j.retry_after>unixepoch() THEN 'retry' ELSE 'queued' END AS phase
         FROM managed_audio a LEFT JOIN local_embedding_analysis j
            ON j.device_id=?1 AND j.model_key=?2 AND j.recording_id=a.recording_id
            AND j.asset_id=a.asset_id
         ORDER BY CASE WHEN a.recording_id IN (SELECT value FROM json_each(?3)) THEN 0
            WHEN j.complete=1 THEN 3 WHEN j.retry_after>unixepoch() THEN 2 ELSE 1 END,
            a.saved_at DESC, a.recording_id LIMIT 40",
    )
    .bind(&device)
    .bind(&model)
    .bind(&active_ids)
    .fetch_all(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    for track in &mut tracks {
        if let Some(current) = active
            .iter()
            .find(|t| track.phase != "complete" && t.id.to_string() == track.recording_id)
        {
            track.phase = current.phase.into();
        }
    }
    let effective = parallelism.min(server_limit.unwrap_or(settings::MAX_PARALLELISM));
    let (timing_samples, average_analysis_ms, rate_ms) = match model.as_deref() {
        Some(key) => timing::read(&mut profile.database, &device, key, effective)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
        None => (0, None, None),
    };
    let estimated_remaining_ms = if !active.is_empty() && pool_parallelism != effective {
        None
    } else {
        timing::estimate(phase, total - complete, rate_ms)
    };
    Ok(AnalysisStatus {
        phase,
        recording_id,
        total,
        complete,
        retry,
        model_known: model.is_some(),
        parallelism,
        active_count: active.len() as u8,
        analyzing_count: active
            .iter()
            .filter(|track| track.phase == "analyzing")
            .count() as u8,
        server_limit,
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
    fn activity_reserves_distinct_tracks_and_claims_and_isolates_profiles() {
        let first = Scope {
            path: PathBuf::from("first"),
            device: Uuid::new_v4(),
        };
        let other = Scope {
            path: PathBuf::from("other"),
            device: first.device,
        };
        let mut activity = Activity::default();
        activity.begin(&first, 5);
        activity.server_limit(Some(2));
        assert_eq!(activity.effective_limit(&first), Some(2));
        assert_eq!(activity.effective_limit(&other), None);
        activity.model(Some("model".into()));
        let one = Uuid::new_v4();
        let two = Uuid::new_v4();
        activity.recording(0, one);
        activity.recording(1, two);
        activity.slot_phase(0, "analyzing");
        assert!(activity.reserved().contains(&one.to_string()));
        assert!(activity.reserved().contains(&two.to_string()));
        assert!(activity.claim(one));
        assert!(!activity.claim(one));
        assert!(activity.claim(two));
        activity.release_claim(one);
        assert!(activity.claim(one));
        activity.clear_slot(0);
        assert!(!activity.reserved().contains(&one.to_string()));
        assert!(!activity.current.as_ref().unwrap().matches(&other));
        activity.begin(&first, 2);
        let same = activity.current.as_ref().unwrap();
        assert_eq!(same.model_key.as_deref(), Some("model"));
        assert!(same.slots.iter().all(Option::is_none));
        activity.begin(&other, 1);
        let new = activity.current.as_ref().unwrap();
        assert_eq!(new.model_key, None);
        assert!(new.slots.iter().all(Option::is_none));
        assert_eq!(new.phase, "checking");
    }
}
