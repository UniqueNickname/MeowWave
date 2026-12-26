//! Profile-private queue projection enriched by the scoped Server status batch.
use super::*;

pub(crate) async fn queue(
    auth: &AuthClient,
) -> Result<Vec<crate::downloads::QueuedDownload>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let scope = ProfileScope {
        path: profile.path.clone(),
        device: profile.device,
    };
    let mut rows = queue_rows(&mut profile.database, profile.device).await?;
    drop(profile);
    let ids: Vec<String> = rows
        .iter()
        .filter_map(|row| row.storage_operation_id().map(str::to_owned))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let statuses = crate::library::catalog::storage::download_statuses(auth, &scope, &ids).await?;
    for row in &mut rows {
        if let Some(status) = row.storage_operation_id().and_then(|id| statuses.get(id)) {
            row.apply_storage_progress(status);
        }
    }
    Ok(rows)
}

pub(super) async fn queue_rows(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<Vec<crate::downloads::QueuedDownload>, AudioError> {
    sqlx::query_as(
        "SELECT operation_id, recording_id,
         coalesce(json_extract(display_metadata,'$.title'), json_extract(payload,'$.title')) AS title,
         json_extract(display_metadata,'$.artist') AS artist,
         json_extract(display_metadata,'$.album') AS album,
         json_extract(display_metadata,'$.artwork_url') AS artwork_key,
         CASE WHEN download_error='DOWNLOAD_WAITING_FOR_SOURCE' THEN 'waiting' WHEN download_error IS NOT NULL THEN 'retry'
              WHEN recording_id IS NULL THEN 'syncing' ELSE 'queued' END AS phase,
         nullif(download_error,'DOWNLOAD_WAITING_FOR_SOURCE') AS error, 'external:' || provider || ':' || external_key AS source_key,
         coalesce(json_extract(display_metadata,'$.discovery_id'), (
           SELECT json_extract(h.candidate_key,'$[0]') FROM discovery_source_hints h
           WHERE json_extract(h.payload,'$.provider')=provider_observations.provider
           AND json_extract(h.payload,'$.external_id')=provider_observations.external_key
           AND json_valid(h.candidate_key) ORDER BY h.observed_at DESC LIMIT 1
         )) AS discovery_id,
         coalesce((SELECT json_extract(c.payload,'$.duration_ms') FROM cached_entities c
                   WHERE c.kind='recording' AND c.entity_id=provider_observations.recording_id),
                  observed_duration_ms, json_extract(payload,'$.duration_ms')) AS duration_ms,
         (SELECT s.op_id FROM storage_audio_sync_sent s WHERE s.device_id=?1 AND s.recording_id=provider_observations.recording_id AND s.generation=0) AS storage_op_id
         FROM provider_observations WHERE device_id=?1 AND download_requested=1
           AND NOT EXISTS (SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=?1 AND d.recording_id=provider_observations.recording_id)
         UNION ALL
         SELECT 'auto:' || l.recording_id, l.recording_id,
                coalesce(json_extract(c.payload,'$.title'), l.recording_id),
                json_extract(c.payload,'$.artists[0].name'), NULL, NULL,
                CASE WHEN i.download_error='DOWNLOAD_WAITING_FOR_SOURCE' THEN 'waiting' WHEN i.download_error IS NOT NULL THEN 'retry' ELSE 'queued' END,
                nullif(i.download_error,'DOWNLOAD_WAITING_FOR_SOURCE'), NULL, NULL, json_extract(c.payload,'$.duration_ms'),
                (SELECT s.op_id FROM storage_audio_sync_sent s LEFT JOIN storage_audio_sync_policy p ON p.device_id=s.device_id
                 WHERE s.device_id=?1 AND s.recording_id=l.recording_id AND s.op_id IS NOT NULL
                   AND (s.generation=0 OR (s.generation=p.generation AND p.enabled=1))
                 ORDER BY s.generation=0 DESC LIMIT 1)
         FROM (SELECT recording_id FROM auto_download_likes WHERE coalesce((SELECT enabled FROM auto_download_policy WHERE device_id=?1),1)=1
               UNION SELECT recording_id FROM playlist_download_tracks WHERE device_id=?1) l
         JOIN cached_entities c ON c.kind='recording' AND c.entity_id=l.recording_id
         LEFT JOIN auto_download_intents i ON i.device_id=?1 AND i.recording_id=l.recording_id
         WHERE coalesce(i.suppressed,0)=0
           AND NOT EXISTS (SELECT 1 FROM managed_audio m WHERE m.recording_id=l.recording_id)
           AND NOT EXISTS (SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=?1 AND d.recording_id=l.recording_id)
           AND NOT EXISTS (SELECT 1 FROM provider_observations o WHERE o.device_id=?1
               AND o.recording_id=l.recording_id AND o.download_requested=1)
         UNION ALL
         SELECT operation_id,recording_id,title,artist,NULL,NULL,
                CASE WHEN error='DOWNLOAD_WAITING_FOR_SOURCE' THEN 'waiting' WHEN error IS NOT NULL THEN 'retry' ELSE 'queued' END,nullif(error,'DOWNLOAD_WAITING_FOR_SOURCE'),
                CASE WHEN youtube_id IS NULL THEN 'storage' ELSE 'external:youtube:'||youtube_id END,discovery_id,duration_ms,sync_op_id
         FROM storage_discovery_downloads WHERE device_id=?1
         UNION ALL
         SELECT operation_id,recording_id,title,artist,album,NULL,
                CASE WHEN error IS NOT NULL THEN 'retry'
                     WHEN processing=1 THEN 'resolving' ELSE 'queued' END,
                error,CASE WHEN source_kind='vk' THEN 'local-file:vk' WHEN review_mode IS NULL THEN 'local-file' ELSE 'local-file:youtube' END,discovery_id,duration_ms,NULL
         FROM local_file_queue WHERE device_id=?1
         ORDER BY operation_id",
    )
    .bind(device.to_string())
    .fetch_all(db)
    .await
    .map_err(storage_error)
}
