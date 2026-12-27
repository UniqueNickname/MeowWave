WITH RECURSIVE preferred(recording_id,device_id) AS (
    SELECT d.recording_id,d.device_id FROM device_availability d
    JOIN devices dev ON dev.id=d.device_id AND dev.revoked_at IS NULL
    JOIN users u ON u.id=d.user_id AND u.status='active'
    WHERE d.state='available'
    UNION SELECT r.merged_to,p.device_id FROM preferred p
    JOIN recordings r ON r.id=p.recording_id WHERE r.merged_to IS NOT NULL
),
node_sources(node_id,provider) AS (
    SELECT n.id,s.value FROM storage_nodes n
    JOIN json_each(n.capabilities,'$.sources') s
    JOIN json_each(?11) enabled ON enabled.value=s.value
    WHERE coalesce(json_extract(n.capabilities,'$.ffprobe'),1)=1
      AND (s.value NOT IN ('youtube','soundcloud','netease','flacora')
           OR (s.value IN ('youtube','soundcloud','netease')
               AND json_extract(n.capabilities,'$.ytdlp')=1)
           OR (s.value='flacora' AND json_extract(n.capabilities,'$.flacora')=1))
),
cache_owners(recording_id,node_id) AS (
    SELECT c.recording_id,c.node_id FROM storage_cache_entries c
    JOIN storage_nodes n ON n.id=c.node_id
    WHERE c.generation=n.generation AND c.expires_at>?5
      AND n.role='builtin' AND n.enabled=1 AND n.revoked_at IS NULL
      AND coalesce(json_extract(n.capabilities,'$.ffprobe'),1)=1
      AND n.forgotten=0 AND n.last_heartbeat>?9 AND n.disk_free_bytes>0
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d WHERE d.node_id=n.id AND d.completed_at IS NULL)
),
compatible_audio(job_id,node_id) AS NOT MATERIALIZED (
    SELECT j.id,s.node_id FROM storage_jobs j CROSS JOIN node_sources s
    WHERE j.recording_id IS NOT NULL
      AND (j.source_preferences IS NULL OR EXISTS (SELECT 1 FROM json_each(j.source_preferences) pref WHERE pref.value=s.provider)) AND (
      (j.manual_youtube_id IS NOT NULL AND s.provider='youtube') OR (j.manual_youtube_id IS NULL AND (
        (j.waiting_for_source=0 AND EXISTS (
            SELECT 1 FROM recordings r
            JOIN recording_credits c ON c.recording_id=r.id AND c.role='credited'
              AND c.position=(SELECT min(position) FROM recording_credits
                              WHERE recording_id=r.id AND role='credited')
            JOIN artists a ON a.id=c.artist_id
            WHERE r.id=j.recording_id AND r.duration_ms BETWEEN 1 AND 1200000
              AND length(trim(r.title))>0 AND length(trim(a.name)) BETWEEN 1 AND 200
        )) OR EXISTS (
            WITH RECURSIVE linked(id) AS (
                SELECT j.recording_id UNION SELECT r.id FROM recordings r
                JOIN linked l ON r.merged_to=l.id
            )
            SELECT 1 FROM recording_sources d JOIN linked l ON d.recording_id=l.id
            WHERE d.provider=s.provider AND (j.waiting_for_source=0
                OR EXISTS (SELECT 1 FROM storage_source_observations o WHERE o.source_id=d.id)
                OR EXISTS (SELECT 1 FROM playback_source_observations o WHERE o.source_id=d.id))
        )
    )))
)
UPDATE storage_jobs SET status = 'running', attempt = attempt + 1,
    fence = fence + 1, node_id = ?1, lease_generation = ?2,
    lease_until = ?3, error_code = NULL, waiting_for_source=0
WHERE id = (
    SELECT j.id FROM storage_jobs j
    WHERE (j.kind = ?4 OR (?4 = 'download' AND j.kind IN ('resolve', 'audio')))
      AND (j.quality_profile IN ('original','playback') OR j.quality_profile LIKE 'improve:%')
      AND j.status IN ('queued', 'retry')
      AND j.next_attempt_at <= ?5 AND j.attempt < ?6
      AND (j.quality_profile<>'original' OR j.kind='artwork' OR NOT EXISTS (
          SELECT 1 FROM storage_jobs play WHERE play.recording_id=j.recording_id
            AND play.quality_profile='playback' AND play.status IN ('queued','retry','running')
      ))
      AND (j.quality_profile<>'original' OR j.kind='artwork' OR j.manual_youtube_id IS NOT NULL
          OR NOT EXISTS (SELECT 1 FROM cache_owners c WHERE c.recording_id=j.recording_id)
          OR EXISTS (SELECT 1 FROM cache_owners c WHERE c.recording_id=j.recording_id AND c.node_id=?1))

      AND (?7 OR j.quality_profile='playback' OR EXISTS (
          SELECT 1 FROM storage_batches b WHERE b.id = j.batch_id
          AND b.cancelled_at IS NULL
      ))
    AND (j.quality_profile='playback' OR j.quality_profile LIKE 'improve:%' OR NOT EXISTS (
        SELECT 1 FROM storage_local_import_targets local_import
        WHERE local_import.recording_id=j.recording_id))
    -- A manual download can race an ordinary local offer. Exact imports above
    -- still require the selected bytes, and only a queued job can be leased.
    AND (j.quality_profile='playback' OR j.quality_profile LIKE 'improve:%' OR EXISTS (
        SELECT 1 FROM storage_manual_requests m WHERE m.recording_id=j.recording_id
    ) OR NOT EXISTS (
        SELECT 1 FROM preferred p WHERE (p.recording_id=j.recording_id
          OR EXISTS (SELECT 1 FROM release_tracks t
            WHERE t.release_id=j.release_id AND t.recording_id=p.recording_id))
        AND (j.created_at > ?5-30000 OR EXISTS (
          SELECT 1 FROM storage_client_upload_presence live
          WHERE live.device_id=p.device_id AND live.last_seen>?5-60000)
          OR EXISTS (SELECT 1 FROM storage_playback_presence play
            WHERE play.recording_id=j.recording_id AND play.last_seen>?5-60000))
        AND NOT EXISTS (SELECT 1 FROM storage_client_upload_skips skip
          WHERE skip.job_id=j.id AND skip.device_id=p.device_id AND skip.until_ms>?5)
      ))
     AND (j.kind='artwork' OR (j.quality_profile='original' AND j.manual_youtube_id IS NULL AND EXISTS (
          SELECT 1 FROM cache_owners c WHERE c.recording_id=j.recording_id AND c.node_id=?1
      )) OR EXISTS (
          SELECT 1 FROM compatible_audio c WHERE c.job_id=j.id AND c.node_id=?1
      ) OR (j.manual_youtube_id IS NULL AND EXISTS (
          SELECT 1 FROM storage_nodes legacy WHERE legacy.id=?1 AND legacy.role='builtin'
            AND json_type(legacy.capabilities,'$.sources') IS NULL
            AND coalesce(json_extract(legacy.capabilities,'$.ffprobe'),1)=1
            AND (j.source_preferences IS NULL OR EXISTS (SELECT 1 FROM json_each(j.source_preferences) pref JOIN json_each(?11) enabled ON enabled.value=pref.value))
            AND (j.waiting_for_source=0 OR EXISTS (
                WITH RECURSIVE linked(id) AS (
                    SELECT j.recording_id UNION SELECT r.id FROM recordings r
                    JOIN linked l ON r.merged_to=l.id
                )
                SELECT 1 FROM recording_sources d JOIN linked l ON d.recording_id=l.id
                JOIN json_each(?11) enabled ON enabled.value=d.provider
                WHERE (j.source_preferences IS NULL OR EXISTS (SELECT 1 FROM json_each(j.source_preferences) pref WHERE pref.value=d.provider))
                  AND (EXISTS (SELECT 1 FROM storage_source_observations o WHERE o.source_id=d.id)
                   OR EXISTS (SELECT 1 FROM playback_source_observations o WHERE o.source_id=d.id))
            ))
      )))
      AND (?8 OR (j.quality_profile='original' AND j.manual_youtube_id IS NULL AND EXISTS (SELECT 1 FROM cache_owners c WHERE c.recording_id=j.recording_id AND c.node_id=?1)) OR NOT EXISTS (
         SELECT 1 FROM storage_nodes n2
         WHERE n2.preferred = 1 AND n2.enabled = 1 AND n2.revoked_at IS NULL
           AND n2.forgotten = 0 AND n2.last_heartbeat > ?9 AND n2.disk_free_bytes > 0
           AND n2.id <> ?1
           AND NOT EXISTS (SELECT 1 FROM storage_deletions d WHERE d.node_id=n2.id AND d.completed_at IS NULL)
           AND (n2.role = 'builtin' OR (n2.role = 'external' AND j.kind IN ('resolve', 'audio')))
           AND (SELECT count(*) FROM storage_jobs rj
                WHERE rj.status = 'running' AND rj.node_id = n2.id)
               < min(?10, coalesce(n2.max_concurrent_jobs, ?10))
           AND (j.kind='artwork' OR EXISTS (
                  SELECT 1 FROM compatible_audio c WHERE c.job_id=j.id AND c.node_id=n2.id
              ))
     ))
    ORDER BY
        CASE
            WHEN j.quality_profile IN ('original','playback') AND EXISTS (SELECT 1 FROM storage_playback_presence now_playing
              WHERE now_playing.recording_id=j.recording_id AND now_playing.position=0
                AND now_playing.last_seen>?5-60000) THEN 0
            WHEN j.quality_profile IN ('original','playback') AND EXISTS (SELECT 1 FROM storage_playback_presence queued
              WHERE queued.recording_id=j.recording_id AND queued.last_seen>?5-60000) THEN 1
            ELSE 2
        END,
        j.priority DESC, j.created_at, j.id LIMIT 1
)
RETURNING id, recording_id, release_id, kind, quality_profile,
          attempt, fence, lease_until
