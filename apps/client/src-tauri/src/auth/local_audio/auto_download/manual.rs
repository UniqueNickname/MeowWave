use super::*;

pub(crate) async fn next_manual(auth: &AuthClient) -> Result<Option<Candidate>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let id: Option<String> = sqlx::query_scalar(
        "SELECT recording_id FROM provider_observations
         WHERE device_id=? AND recording_id IS NOT NULL AND download_requested=1
           AND download_after<=unixepoch()
         ORDER BY download_after,operation_id LIMIT 1",
    )
    .bind(profile.device.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(storage_error)?;
    let Some(id) = id else {
        return Ok(None);
    };
    Ok(Some(Candidate {
        scope: ProfileScope {
            path: profile.path.clone(),
            device: profile.device,
        },
        recording: Uuid::parse_str(&id).map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
    }))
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
    let done = matches!(result, Ok(()) | Err(AudioError::DownloadCanceled));
    let delay = if matches!(result, Err(AudioError::DownloadBusy)) {
        15
    } else {
        300
    };
    sqlx::query(
        "UPDATE provider_observations SET download_requested=?, download_after=unixepoch()+?,
         download_error=?
         WHERE device_id=? AND recording_id=? AND download_requested=1",
    )
    .bind(!done)
    .bind(delay)
    .bind(result.as_ref().err().map(crate::downloads::error_code))
    .bind(profile.device.to_string())
    .bind(candidate.recording.to_string())
    .execute(&mut profile.database)
    .await
    .map_err(storage_error)?;
    Ok(())
}

pub(crate) async fn queue(
    auth: &AuthClient,
) -> Result<Vec<crate::downloads::QueuedDownload>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    sqlx::query_as(
        "SELECT operation_id, recording_id, json_extract(payload,'$.title') AS title,
         CASE WHEN download_error IS NOT NULL THEN 'retry'
              WHEN recording_id IS NULL THEN 'syncing' ELSE 'queued' END AS phase,
         download_error AS error
         FROM provider_observations WHERE device_id=?1 AND download_requested=1
         UNION ALL
         SELECT 'auto:' || l.recording_id, l.recording_id,
                coalesce(json_extract(c.payload,'$.title'), l.recording_id), 'queued', NULL
         FROM auto_download_likes l
         JOIN cached_entities c ON c.kind='recording' AND c.entity_id=l.recording_id
         LEFT JOIN auto_download_policy p ON p.device_id=?1
         LEFT JOIN auto_download_intents i ON i.device_id=?1 AND i.recording_id=l.recording_id
         WHERE coalesce(p.enabled,1)=1 AND coalesce(i.suppressed,0)=0
           AND NOT EXISTS (SELECT 1 FROM managed_audio m WHERE m.recording_id=l.recording_id)
           AND NOT EXISTS (SELECT 1 FROM provider_observations o WHERE o.device_id=?1
               AND o.recording_id=l.recording_id AND o.download_requested=1)
         ORDER BY operation_id",
    )
    .bind(profile.device.to_string())
    .fetch_all(&mut profile.database)
    .await
    .map_err(storage_error)
}
