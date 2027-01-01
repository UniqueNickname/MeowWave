use super::*;

pub(crate) async fn next_manual(auth: &AuthClient) -> Result<Option<Candidate>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    if let Some(candidate) = super::storage_discovery::next(&mut profile).await? {
        return Ok(Some(candidate));
    }
    let id = next_manual_row(&mut profile.database, profile.device).await?;
    let Some((id, youtube_id, ignore_duration, discovery_id)) = id else {
        return Ok(None);
    };
    sqlx::query(
        "UPDATE provider_observations SET download_error=NULL
         WHERE device_id=? AND recording_id=? AND download_requested=1",
    )
    .bind(profile.device.to_string())
    .bind(&id)
    .execute(&mut profile.database)
    .await
    .map_err(storage_error)?;
    Ok(Some(Candidate {
        scope: ProfileScope {
            path: profile.path.clone(),
            device: profile.device,
        },
        recording: Uuid::parse_str(&id).map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
        discovery_id,
        youtube_id,
        ignore_duration,
        storage_operation: None,
    }))
}

type ManualRow = (String, Option<String>, bool, Option<String>);

async fn next_manual_row(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<Option<ManualRow>, AudioError> {
    sqlx::query_as(
        "SELECT recording_id, CASE WHEN manual_youtube=1 AND provider='youtube' THEN external_key END,
                CASE WHEN manual_youtube=1 AND provider='youtube' THEN ignore_duration ELSE 0 END,
                json_extract(display_metadata,'$.discovery_id')
         FROM provider_observations
         WHERE device_id=? AND recording_id IS NOT NULL AND download_requested=1
           AND download_after<=unixepoch()
           AND (download_error IS NULL OR download_error='DOWNLOAD_BUSY')
           AND NOT EXISTS (SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=provider_observations.device_id AND d.recording_id=provider_observations.recording_id)
           AND NOT EXISTS (SELECT 1 FROM local_file_queue f
             WHERE f.device_id=provider_observations.device_id AND
             (f.recording_id=provider_observations.recording_id
              OR f.discovery_id IN (
                SELECT json_extract(provider_observations.display_metadata,'$.discovery_id')
                UNION SELECT alias_id FROM verified_discovery_recording_aliases
                      WHERE discovery_id=json_extract(provider_observations.display_metadata,'$.discovery_id')
              )))
         ORDER BY manual_youtube DESC,download_after,operation_id LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(db)
    .await
    .map_err(storage_error)
}

pub(crate) async fn finish_manual(
    auth: &AuthClient,
    candidate: &Candidate,
    result: &Result<(), AudioError>,
) -> Result<(), AudioError> {
    let mut profile = LocalAudioProfile::open(auth, Some(&candidate.scope.path)).await?;
    if profile.device != candidate.scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    if candidate.storage_operation.is_some() {
        super::storage_discovery::finish(&mut profile, candidate, result).await?;
        if result.is_err() {
            return Ok(());
        }
    }
    finish_rows(
        &mut profile.database,
        profile.device,
        candidate.recording,
        candidate.discovery_id.as_deref(),
        result,
    )
    .await
}

async fn finish_rows(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    discovery_id: Option<&str>,
    result: &Result<(), AudioError>,
) -> Result<(), AudioError> {
    let done = matches!(result, Ok(()) | Err(AudioError::DownloadCanceled));
    let delay = if matches!(
        result,
        Err(AudioError::DownloadBusy | AudioError::DownloadStorageWaiting)
    ) {
        15
    } else {
        300
    };
    sqlx::query(
        "UPDATE provider_observations SET download_requested=?, download_after=unixepoch()+?,
         download_error=?
         WHERE device_id=? AND download_requested=1
           AND (recording_id=? OR json_extract(display_metadata,'$.discovery_id') IN (
                SELECT ?6 UNION SELECT alias_id FROM verified_discovery_recording_aliases
                                WHERE discovery_id=?6
           ))",
    )
    .bind(!done)
    .bind(delay)
    .bind(
        result
            .as_ref()
            .err()
            .filter(|error| {
                !matches!(
                    **error,
                    AudioError::DownloadBusy | AudioError::DownloadStorageWaiting
                )
            })
            .map(crate::downloads::error_code),
    )
    .bind(device.to_string())
    .bind(recording.to_string())
    // Only successful acquisition satisfies sibling requests. A failure
    // keeps the independent fallback source eligible to run.
    .bind(discovery_id.filter(|id| {
        result.is_ok() && meowwave_native_music::discovery_id::Entity::Track.valid(id)
    }))
    .execute(db)
    .await
    .map_err(storage_error)?;
    Ok(())
}

mod queue;
pub(crate) use queue::queue;
#[cfg(test)]
use queue::queue_rows;

pub(crate) async fn retry(auth: &AuthClient, operation: &str) -> Result<bool, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    if operation.starts_with("storage:") {
        return super::storage_discovery::retry(&mut profile, operation).await;
    }
    let device = profile.device.to_string();
    let changed = if operation.starts_with("local-file:") {
        sqlx::query(
            "UPDATE local_file_queue SET error=NULL,processing=0 WHERE device_id=? AND operation_id=? AND error IS NOT NULL",
        )
        .bind(&device)
        .bind(operation)
        .execute(&mut profile.database)
        .await
    } else if let Some(recording) = operation.strip_prefix("auto:") {
        let id = Uuid::parse_str(recording).map_err(|_| AudioError::AudioUnavailable)?;
        let mut tx=profile.database.begin_with("BEGIN IMMEDIATE").await.map_err(storage_error)?;
        let updated=sqlx::query(
            "UPDATE auto_download_intents SET next_attempt_at=0, download_error=NULL
             WHERE device_id=? AND recording_id=? AND suppressed=0 AND download_error IS NOT NULL",
        )
        .bind(&device)
        .bind(id.to_string())
        .execute(&mut *tx)
        .await.map_err(storage_error)?.rows_affected();
        if updated!=0 {
            let op=crate::library::storage_audio_sync::explicit(&mut tx,profile.device,id).await.map_err(storage_error)?;
            sqlx::query("INSERT INTO storage_audio_sync_sent(device_id,recording_id,generation,op_id) VALUES(?,?,0,?) ON CONFLICT(device_id,recording_id,generation) DO UPDATE SET op_id=excluded.op_id")
                .bind(&device).bind(id.to_string()).bind(op).execute(&mut *tx).await.map_err(storage_error)?;
        }
        tx.commit().await.map_err(storage_error)?;
        auth.wake.notice(crate::profile_work::wake::Lane::Reports);
        return Ok(updated!=0);
    } else {
        sqlx::query(
            "UPDATE provider_observations SET download_after=0, next_attempt_at=0, download_error=NULL
             WHERE device_id=? AND operation_id=? AND download_requested=1
               AND download_error IS NOT NULL",
        )
        .bind(&device)
        .bind(operation)
        .execute(&mut profile.database)
        .await
    }
    .map_err(storage_error)?
    .rows_affected();
    Ok(changed != 0)
}

pub(crate) async fn discard(auth: &AuthClient, operation: &str) -> Result<bool, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let device = profile.device;
    discard_row(&mut profile.database, device, operation).await
}

pub(super) async fn discard_row(
    db: &mut SqliteConnection,
    device: Uuid,
    operation: &str,
) -> Result<bool, AudioError> {
    let device = device.to_string();
    let changed = if operation.starts_with("storage:") {
        let mut tx=db.begin_with("BEGIN IMMEDIATE").await.map_err(storage_error)?;
        let removed:Option<String>=sqlx::query_scalar("DELETE FROM storage_discovery_downloads WHERE device_id=? AND operation_id=? RETURNING recording_id")
            .bind(&device).bind(operation).fetch_optional(&mut *tx).await.map_err(storage_error)?;
        if let Some(recording)=removed.as_deref() {
            sqlx::query("UPDATE provider_observations SET download_requested=0,download_error=NULL WHERE device_id=? AND recording_id=? AND download_requested=1")
                .bind(&device).bind(recording).execute(&mut *tx).await.map_err(storage_error)?;
        }
        tx.commit().await.map_err(storage_error)?;
        return Ok(removed.is_some());
    } else if operation.starts_with("local-file:") {
        sqlx::query(
            "DELETE FROM local_file_queue WHERE device_id=? AND operation_id=? AND processing=0",
        )
        .bind(&device)
        .bind(operation)
        .execute(db)
        .await
    } else if let Some(recording) = operation.strip_prefix("auto:") {
        let id = Uuid::parse_str(recording).map_err(|_| AudioError::AudioUnavailable)?;
        sqlx::query(
            "INSERT INTO auto_download_intents (device_id,recording_id,suppressed)
             VALUES (?,?,1) ON CONFLICT(device_id,recording_id) DO UPDATE SET suppressed=1,download_error=NULL",
        )
        .bind(&device)
        .bind(id.to_string())
        .execute(db)
        .await
    } else {
        sqlx::query(
            "UPDATE provider_observations SET download_requested=0,download_error=NULL
             WHERE device_id=? AND operation_id=? AND download_requested=1",
        )
        .bind(&device)
        .bind(operation)
        .execute(db)
        .await
    }
    .map_err(storage_error)?
    .rows_affected();
    Ok(changed != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn canonical_storage_queue_is_device_scoped_and_can_be_discarded() {
        let directory = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&directory.path().join("profile.sqlite"))
                .await;
        let device = Uuid::new_v4();
        let other = Uuid::new_v4();
        let recording = Uuid::new_v4();
        for (id, operation) in [(device, "storage:first"), (other, "storage:other")] {
            sqlx::query("INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,discovery_id,title) VALUES(?,?,?,?,?,?)")
                .bind(id.to_string()).bind(recording.to_string()).bind(operation).bind(Uuid::new_v4().to_string()).bind("123").bind("Synthetic recording")
                .execute(&mut db).await.unwrap();
        }
        let rows = serde_json::to_value(queue_rows(&mut db, device).await.unwrap()).unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["source_key"], "storage");
        assert!(!discard_row(&mut db, device, "storage:other").await.unwrap());
        assert!(discard_row(&mut db, device, "storage:first").await.unwrap());
        assert!(queue_rows(&mut db, device).await.unwrap().is_empty());
        assert_eq!(queue_rows(&mut db, other).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failed_transfers_wait_for_explicit_retry_and_local_files_take_precedence() {
        let directory = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&directory.path().join("profile.sqlite"))
                .await;
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO provider_observations
             (device_id,provider,external_key,operation_id,payload,recording_id,download_requested,download_error)
             VALUES (?, 'youtube','abcdefghijk','job',json_object('title','Track'),?,1,'EXTERNAL_SOURCE_MISSING')",
        )
        .bind(device.to_string())
        .bind(&recording)
        .execute(&mut db)
        .await
        .unwrap();
        assert!(next_manual_row(&mut db, device).await.unwrap().is_none());
        sqlx::query("UPDATE provider_observations SET download_error='DOWNLOAD_BUSY'")
            .execute(&mut db)
            .await
            .unwrap();
        assert_eq!(
            next_manual_row(&mut db, device).await.unwrap().unwrap().0,
            recording
        );
        sqlx::query(
            "INSERT INTO local_file_queue (operation_id,device_id,recording_id,source_path,title)
             VALUES ('local-file:test',?,?, 'track.mp3','Track')",
        )
        .bind(device.to_string())
        .bind(&recording)
        .execute(&mut db)
        .await
        .unwrap();
        assert!(next_manual_row(&mut db, device).await.unwrap().is_none());
        assert_eq!(queue_rows(&mut db, device).await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn successful_download_fulfills_other_sources_for_the_same_exact_track_only() {
        let directory = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&directory.path().join("profile.sqlite"))
                .await;
        let device = Uuid::new_v4();
        let independent = Uuid::new_v4();
        let original = Uuid::new_v4();
        sqlx::query("INSERT INTO verified_discovery_recording_pairs VALUES ('mc-t-194536113698861056','2522476051')")
            .execute(&mut db).await.unwrap();
        for (owner, provider, source, recording, discovery) in [
            (device, "hitmos_fm", "first", Some(original), "2522476051"),
            (
                device,
                "soundcloud",
                "alias",
                Some(Uuid::new_v4()),
                "mc-t-194536113698861056",
            ),
            (device, "youtube", "unpublished", None, "2522476051"),
            (
                device,
                "soundcloud",
                "other_version",
                Some(Uuid::new_v4()),
                "2522476052",
            ),
            (
                independent,
                "hitmos_fm",
                "other_device",
                Some(Uuid::new_v4()),
                "2522476051",
            ),
        ] {
            sqlx::query(
                "INSERT INTO provider_observations
                 (device_id,provider,external_key,operation_id,payload,recording_id,download_requested,display_metadata)
                 VALUES (?,?,?,?,json_object('title','Same display title'),?,1,json_object('discovery_id',?))",
            )
            .bind(owner.to_string())
            .bind(provider)
            .bind(source)
            .bind(source)
            .bind(recording.map(|id| id.to_string()))
            .bind(discovery)
            .execute(&mut db)
            .await
            .unwrap();
        }
        async fn pending(db: &mut SqliteConnection) -> Vec<String> {
            sqlx::query_scalar::<_, String>(
                "SELECT external_key FROM provider_observations
                 WHERE download_requested=1 ORDER BY external_key",
            )
            .fetch_all(db)
            .await
            .unwrap()
        }
        finish_rows(
            &mut db,
            device,
            original,
            Some("2522476051"),
            &Err(AudioError::ExternalAudioUnavailable),
        )
        .await
        .unwrap();
        assert_eq!(pending(&mut db).await.len(), 5);
        finish_rows(&mut db, device, original, Some("2522476051"), &Ok(()))
            .await
            .unwrap();
        assert_eq!(
            pending(&mut db).await,
            vec!["other_device", "other_version"]
        );
        let count = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM provider_observations")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(count, 5);
    }

    #[tokio::test]
    async fn queue_exposes_display_metadata_even_before_catalog_registration() {
        let directory = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&directory.path().join("profile.sqlite"))
                .await;
        let device = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO provider_observations
             (device_id,provider,external_key,operation_id,payload,download_requested,display_metadata)
             VALUES (?, 'youtube','abcdefghijk','job',json_object('title','Provider title','duration_ms',183000),1,
                     json_object('title','Album track','artist','Artist','album','Album',
                                 'artwork_url','https://cdn-images.dzcdn.net/cover','discovery_id','123'))",
        )
        .bind(device.to_string())
        .execute(&mut db)
        .await
        .unwrap();
        let jobs = queue_rows(&mut db, device).await.unwrap();
        let rows = serde_json::to_value(jobs).unwrap();
        assert_eq!(rows[0]["title"], "Album track");
        assert_eq!(rows[0]["artist"], "Artist");
        assert_eq!(rows[0]["album"], "Album");
        assert_eq!(rows[0]["artwork_key"], "https://cdn-images.dzcdn.net/cover");
        assert_eq!(rows[0]["phase"], "syncing");
        assert_eq!(rows[0]["duration_ms"], 183_000);
        assert!(!discard_row(&mut db, Uuid::new_v4(), "job").await.unwrap());
        assert!(discard_row(&mut db, device, "job").await.unwrap());
        assert!(queue_rows(&mut db, device).await.unwrap().is_empty());
        assert!(queue_rows(&mut db, Uuid::new_v4())
            .await
            .unwrap()
            .is_empty());
    }
}
