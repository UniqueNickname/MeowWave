use super::*;

impl DownloadService {
    pub(crate) async fn cancel_all(&self, auth: &AuthClient) -> Result<(), AudioError> {
        let target = scope(auth).await?;
        self.cancel_generation.fetch_add(1, Ordering::AcqRel);
        // Request the maintenance lease and keep canceling the matching active
        // job until it releases the lease. A job already committing finishes
        // normally, preserving the verified file.
        let lease = self.maintenance.lock();
        tokio::pin!(lease);
        let _lease = loop {
            self.cancel_active_for(&target)?;
            tokio::select! {
                lease = &mut lease => break lease,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
        };
        let mut profile = LocalAudioProfile::open(auth, Some(&target.path)).await?;
        if profile.device != target.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        crate::library::local_audio::auto_download::cancel_all(&mut profile).await?;
        // Fence candidates selected before the durable cancellation committed.
        self.cancel_generation.fetch_add(1, Ordering::AcqRel);
        Ok(())
    }

    fn cancel_active_for(&self, scope: &ProfileScope) -> Result<(), AudioError> {
        let active = lock(&self.active)?;
        if let Some(job) = active.as_ref().filter(|job| &job.scope == scope) {
            let mut state = lock(&job.state)?;
            if matches!(
                state.phase,
                Phase::Resolving | Phase::Waiting | Phase::Downloading | Phase::Verifying
            ) {
                state.phase = Phase::Canceled;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_active_is_scoped_and_does_not_interrupt_commit() {
        let service = DownloadService::default();
        let target = ProfileScope {
            path: "test.sqlite".into(),
            device: Uuid::new_v4(),
        };
        let other = ProfileScope {
            path: target.path.clone(),
            device: Uuid::new_v4(),
        };
        let job = Arc::new(Job {
            scope: target.clone(),
            state: Mutex::new(DownloadStatus {
                recording_id: Uuid::new_v4(),
                phase: Phase::Downloading,
                bytes: 42,
                deferred: false,
                error: None,
                attempt: None,
            }),
            byte_budget: 100,
            automatic: false,
            upgrade: None,
        });
        *lock(&service.active).unwrap() = Some(job.clone());
        service.cancel_active_for(&other).unwrap();
        assert_eq!(lock(&job.state).unwrap().phase, Phase::Downloading);
        service.cancel_active_for(&target).unwrap();
        assert_eq!(lock(&job.state).unwrap().phase, Phase::Canceled);
        assert!(!job.progress(44));
        lock(&job.state).unwrap().phase = Phase::Committing;
        service.cancel_active_for(&target).unwrap();
        assert_eq!(lock(&job.state).unwrap().phase, Phase::Committing);
    }
}
