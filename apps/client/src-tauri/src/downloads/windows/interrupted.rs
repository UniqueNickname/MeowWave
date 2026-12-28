//! Finalize complete, journaled Storage transfers before starting new work.
//! Recovery never starts a provider download or replaces an existing good file.
use super::*;
use crate::library::{
    catalog::storage::recovery,
    local_audio::{
        auto_download::free_bytes,
        managed::{reconcile::Demand, CommitOrigin},
    },
};

impl DownloadService {
    pub(super) async fn recover_interrupted(&self, auth: &AuthClient) -> Result<bool, AudioError> {
        let _lease = self
            .maintenance
            .try_lock()
            .map_err(|_| AudioError::DownloadBusy)?;
        let scope = scope(auth).await?;
        let scan_scope = scope.clone();
        let stages = tauri::async_runtime::spawn_blocking(move || recovery::list(&scan_scope))
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let now = std::time::Instant::now();
        lock(&self.recovery_retry)?.retain(|_, deadline| *deadline > now);
        for stage in stages {
            if lock(&self.recovery_retry)?.contains_key(&stage.directory) {
                continue;
            }
            let requested = stage.receipt.requested;
            let recording = stage.receipt.recording;
            let (automatic, budget) = {
                let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
                if profile.device != scope.device {
                    return Err(AudioError::AudioProfileUnavailable);
                }
                let demand = profile
                    .storage_recovery_demand(requested, stage.receipt.operation_id.as_deref())
                    .await?;
                let Some(demand) = demand else {
                    // Discarded local intent must not be revived after restart.
                    stage.discard();
                    continue;
                };
                if let Some((asset, _)) = profile
                    .verified_managed_for_download(requested, None)
                    .await?
                {
                    profile
                        .acknowledge_ready_download(requested, &asset)
                        .await?;
                    stage.discard();
                    return Ok(true);
                }
                // A redirected recording may have become available independently.
                if let Some((asset, _)) = profile.verified_managed(recording).await? {
                    profile
                        .acknowledge_ready_download(requested, &asset)
                        .await?;
                    stage.discard();
                    return Ok(true);
                }
                let automatic = matches!(demand, Demand::Automatic);
                let budget = if automatic {
                    profile.auto_download_capacity(requested, 1).await?
                } else {
                    let directory = profile.managed_directory()?;
                    crate::library::local_audio::layout::ensure_directory(&directory)?;
                    free_bytes(&directory).unwrap_or(0)
                };
                (automatic, budget)
            };
            let (stage, verified) = tauri::async_runtime::spawn_blocking(move || {
                let checked = stage.verified_digest().and_then(|digest| {
                    let duration = inspect(&stage.path, stage.receipt.expected_ms).ok()?;
                    Some((digest, duration))
                });
                (stage, checked)
            })
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
            let Some((digest, duration)) = verified else {
                // Incomplete or corrupt private bytes are never committed.
                stage.discard();
                continue;
            };
            if stage.receipt.size_bytes > budget {
                // Keep complete bytes for when the configured budget permits it.
                continue;
            }
            let job =
                local_file::begin_job(self, scope.clone(), requested, budget, automatic, None)?;
            job.attempt(Phase::Verifying, Some(DownloadAttempt::Storage))?;
            job.progress(stage.receipt.size_bytes);
            let metadata = Metadata::prepare(
                auth,
                &scope,
                recording,
                stage.receipt.artist.as_deref(),
                &stage.path,
            )
            .await;
            let result = async {
                let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
                if profile.device != scope.device {
                    return Err(AudioError::AudioProfileUnavailable);
                }
                // User could have discarded an intent while the file was being checked.
                if profile
                    .storage_recovery_demand(requested, stage.receipt.operation_id.as_deref())
                    .await?
                    .is_none()
                {
                    return Err(AudioError::DownloadCanceled);
                }
                if let Some((asset, _)) = profile
                    .verified_managed_for_download(requested, None)
                    .await?
                {
                    profile
                        .acknowledge_ready_download(requested, &asset)
                        .await?;
                    return Ok(());
                }
                if let Some((asset, _)) = profile.verified_managed(recording).await? {
                    profile
                        .acknowledge_ready_download(requested, &asset)
                        .await?;
                    return Ok(());
                }
                job.check_commit_budget(&mut profile, &stage.path).await?;
                job.advance(Phase::Committing)?;
                let saved = profile
                    .commit_managed(
                        recording,
                        stage.receipt.title.clone(),
                        &stage.path,
                        duration,
                        &metadata,
                        CommitOrigin {
                            expected_bytes: Some((stage.receipt.size_bytes as i64, digest)),
                            ..CommitOrigin::new(stage.receipt.provenance.clone())
                        },
                    )
                    .await?;
                profile
                    .acknowledge_ready_download(requested, &saved)
                    .await?;
                Ok(())
            }
            .await;
            job.finish(&result);
            if matches!(result, Ok(()) | Err(AudioError::DownloadCanceled)) {
                stage.discard();
                return Ok(true);
            }
            // Keep verified bytes for retry without starving unrelated imports and downloads.
            lock(&self.recovery_retry)?.insert(
                stage.directory,
                std::time::Instant::now() + Duration::from_secs(300),
            );
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{offline::tests::signed_grant, OfflineAccess, Role, Session, Status, User};
    use crate::library::catalog::storage::tests::hex_digest;
    use meowwave_native_music::audio_provenance::{AudioProvenance, Delivery};
    use zeroize::Zeroizing;

    fn wav() -> Vec<u8> {
        // One second of synthetic PCM silence; no provider content.
        let samples = 16000_u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + samples).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(8000_u32.to_le_bytes());
        bytes.extend(16000_u32.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(16_u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(samples.to_le_bytes());
        bytes.resize(bytes.len() + samples as usize, 0);
        bytes
    }

    #[tokio::test]
    async fn restart_finalizes_only_complete_digest_verified_authorized_stage() {
        let directory = tempfile::tempdir().unwrap();
        let auth = AuthClient::new(directory.path().join("client")).unwrap();
        let user = User {
            id: Uuid::new_v4(),
            username: "storage-recovery-fixture".into(),
            role: Role::User,
            status: Status::Active,
            version: 1,
        };
        let device = Uuid::new_v4();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let grant = signed_grant(user.id, device, now, now + 600, 1);
        let offline = OfflineAccess::from_reply(None, Some(grant), user.id, device);
        *auth.lock_session().await = Some(Session::fixture(
            "http://127.0.0.1:8787/".parse().unwrap(),
            device,
            Zeroizing::new(String::new()),
            Zeroizing::new(String::new()),
            user,
            offline,
        ));
        let [complete, incomplete, unrequested] = std::array::from_fn(|_| Uuid::new_v4());
        {
            let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
            profile
                .request_storage_audio(&[complete, incomplete])
                .await
                .unwrap();
        }
        let scope = scope(&auth).await.unwrap();
        let data = wav();
        let mut db = crate::library::profile_db::open_database(&scope.path)
            .await
            .unwrap();
        let mut operations = std::collections::BTreeMap::new();
        for id in [complete, incomplete] {
            let op: String = sqlx::query_scalar("SELECT sync_op_id FROM storage_discovery_downloads WHERE device_id=? AND recording_id=?")
                .bind(device.to_string()).bind(id.to_string()).fetch_one(&mut db).await.unwrap();
            operations.insert(id, op);
        }
        drop(db);
        for (recording, content) in [
            (complete, data.as_slice()),
            (incomplete, &data[..128]),
            (unrequested, data.as_slice()),
        ] {
            let receipt = recovery::Receipt {
                device,
                requested: recording,
                recording,
                operation_id: operations.get(&recording).cloned(),
                title: "Synthetic fixture".into(),
                artist: None,
                object_key: hex_digest(&data),
                size_bytes: data.len() as u64,
                mime_type: "audio/wav".into(),
                expected_ms: 1000,
                provenance: AudioProvenance::new(Delivery::Storage, None),
            };
            let stage = recovery::stage(&scope, &receipt).unwrap();
            std::fs::write(stage.path().join("audio.wav"), content).unwrap();
            let _ = stage.keep();
        }
        let service = DownloadService::default();
        let root = LocalAudioProfile::open(&auth, None)
            .await
            .unwrap()
            .managed_directory()
            .unwrap();
        std::fs::create_dir_all(&root).unwrap();
        let obstruction = root.join("Unknown artist");
        std::fs::write(&obstruction, b"not a directory").unwrap();
        assert!(!service.recover_interrupted(&auth).await.unwrap());
        std::fs::remove_file(obstruction).unwrap();
        assert!(!service.recover_interrupted(&auth).await.unwrap());
        assert_eq!(recovery::list(&scope).len(), 1);
        lock(&service.recovery_retry).unwrap().clear();
        assert!(service.recover_interrupted(&auth).await.unwrap());
        assert!(!service.recover_interrupted(&auth).await.unwrap());
        let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
        let (asset, path) = profile.verified_managed(complete).await.unwrap().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), data);
        assert!(asset.duration_ms.abs_diff(1000) <= 50);
        assert!(profile.managed(incomplete).await.unwrap().is_none());
        assert!(profile.managed(unrequested).await.unwrap().is_none());
        assert!(profile
            .storage_recovery_demand(complete, operations.get(&complete).map(String::as_str))
            .await
            .unwrap()
            .is_none());
        assert!(profile
            .storage_recovery_demand(incomplete, operations.get(&incomplete).map(String::as_str))
            .await
            .unwrap()
            .is_some());
        assert!(recovery::list(&scope).is_empty());
    }
}
