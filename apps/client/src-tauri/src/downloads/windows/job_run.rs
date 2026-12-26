use super::{lock, running, Arc, AudioError, DownloadAttempt, Job, LocalAudioProfile, Path, Phase};

// The durable queue stays pending if a profile switch drops the future.
// Its in-memory transfer must still stop and release the active slot.
pub(super) struct JobRun(pub(super) Arc<Job>);

impl std::ops::Deref for JobRun {
    type Target = Arc<Job>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for JobRun {
    fn drop(&mut self) {
        if let Ok(mut state) = lock(&self.0.state) {
            if running(state.phase) {
                state.phase = Phase::Canceled;
            }
        }
    }
}

impl Job {
    pub(super) fn advance(&self, phase: Phase) -> Result<(), AudioError> {
        let mut state = lock(&self.state)?;
        if state.phase == Phase::Canceled {
            return Err(AudioError::DownloadCanceled);
        }
        state.phase = phase;
        Ok(())
    }

    pub(super) fn attempt(
        &self,
        phase: Phase,
        attempt: Option<DownloadAttempt>,
    ) -> Result<(), AudioError> {
        let mut state = lock(&self.state)?;
        if state.phase == Phase::Canceled {
            return Err(AudioError::DownloadCanceled);
        }
        state.phase = phase;
        state.attempt = attempt;
        state.bytes = 0;
        Ok(())
    }

    pub(super) fn storage_progress(
        &self,
        status: &crate::library::catalog::storage::ImprovementJob,
    ) -> Result<(), AudioError> {
        let attempt = match (status.provider, status.stage) {
            (Some(provider), Some(stage)) => DownloadAttempt::StorageProvider { provider, stage },
            _ => DownloadAttempt::Storage,
        };
        self.attempt(Phase::Waiting, Some(attempt))?;
        if let Some(bytes) = status.bytes {
            self.progress(bytes);
        }
        Ok(())
    }

    pub(super) fn local_storage_progress(&self, bytes: u64) -> bool {
        lock(&self.state).is_ok_and(|mut state| {
            if state.phase == Phase::Canceled || bytes > self.byte_budget {
                return false;
            }
            state.phase = Phase::Downloading;
            state.attempt = Some(DownloadAttempt::Storage);
            state.bytes = bytes;
            true
        })
    }

    pub(super) fn progress(&self, bytes: u64) -> bool {
        lock(&self.state).is_ok_and(|mut state| {
            if state.phase == Phase::Canceled {
                return false;
            }
            state.bytes = bytes;
            true
        })
    }

    pub(super) fn transfer_progress(&self, bytes: u64) -> bool {
        bytes <= self.byte_budget && self.progress(bytes)
    }

    pub(super) async fn check_commit_budget(
        &self,
        profile: &mut LocalAudioProfile<'_>,
        path: &Path,
    ) -> Result<(), AudioError> {
        let size = std::fs::metadata(path)
            .map_err(|_| AudioError::FileMissing)?
            .len();
        let recording = lock(&self.state)?.recording_id;
        if size > self.byte_budget
            || (self.automatic && size > profile.auto_download_capacity(recording, 1).await?)
        {
            return Err(AudioError::AudioUnavailable);
        }
        Ok(())
    }

    pub(super) fn finish(&self, result: &Result<(), AudioError>) {
        if let Ok(mut state) = lock(&self.state) {
            if state.phase == Phase::Canceled {
                return;
            }
            match result {
                Ok(()) => state.phase = Phase::Ready,
                Err(AudioError::DownloadStorageWaiting | AudioError::DownloadWaitingForSource) => {
                    state.phase = Phase::Deferred;
                    state.deferred = true;
                    state.error = None;
                }
                Err(error) => {
                    state.phase = Phase::Failed;
                    state.error = Some(*error);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::DownloadStatus;

    #[test]
    fn dropping_a_run_cancels_producer_without_forgetting_the_active_lease() {
        let job = Arc::new(Job {
            scope: super::super::ProfileScope {
                path: "local-test.sqlite".into(),
                device: uuid::Uuid::new_v4(),
            },
            state: std::sync::Mutex::new(DownloadStatus {
                recording_id: uuid::Uuid::new_v4(),
                phase: Phase::Downloading,
                bytes: 0,
                deferred: false,
                error: None,
                attempt: None,
            }),
            byte_budget: 100,
            automatic: false,
            upgrade: None,
        });
        let worker = job.clone();
        drop(JobRun(job.clone()));
        assert_eq!(lock(&job.state).unwrap().phase, Phase::Canceled);
        assert!(!worker.progress(10));
        assert!(Arc::strong_count(&job) > 1);
    }

    #[test]
    fn waiting_for_storage_keeps_progress_until_cancel_or_ready_object() {
        let job = Arc::new(Job {
            scope: super::super::ProfileScope {
                path: "local-test.sqlite".into(),
                device: uuid::Uuid::new_v4(),
            },
            state: std::sync::Mutex::new(DownloadStatus {
                recording_id: uuid::Uuid::new_v4(),
                phase: Phase::Resolving,
                bytes: 0,
                deferred: false,
                error: None,
                attempt: None,
            }),
            byte_budget: 100,
            automatic: false,
            upgrade: None,
        });
        job.attempt(Phase::Waiting, Some(DownloadAttempt::Storage))
            .unwrap();
        assert!(running(Phase::Waiting));
        assert!(job.progress(10));
        drop(JobRun(job.clone()));
        assert_eq!(lock(&job.state).unwrap().phase, Phase::Canceled);
    }
    #[test]
    fn foreground_timeout_keeps_a_nonrunning_wait_not_a_failed_job() {
        let job = Arc::new(Job {
            scope: super::super::ProfileScope {
                path: "local-test.sqlite".into(),
                device: uuid::Uuid::new_v4(),
            },
            state: std::sync::Mutex::new(DownloadStatus {
                recording_id: uuid::Uuid::new_v4(),
                phase: Phase::Waiting,
                bytes: 0,
                deferred: false,
                error: None,
                attempt: Some(DownloadAttempt::Storage),
            }),
            byte_budget: 100,
            automatic: false,
            upgrade: None,
        });
        let run = JobRun(job.clone());
        job.finish(&Err(AudioError::DownloadStorageWaiting));
        drop(run);
        let state = lock(&job.state).unwrap();
        assert_eq!(state.phase, Phase::Deferred);
        assert!(!running(state.phase));
        assert!(state.error.is_none());
        let snapshot = serde_json::to_value(&*state).unwrap();
        assert_eq!(snapshot["phase"], "waiting");
        assert_eq!(snapshot["deferred"], true);
    }
}
