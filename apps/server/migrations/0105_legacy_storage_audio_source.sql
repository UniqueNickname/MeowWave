ALTER TABLE storage_client_upload_leases ADD COLUMN local_file INTEGER NOT NULL DEFAULT 0
    CHECK (local_file IN (0,1));

-- Presentation hints from successful download observations. The original
-- asset FK and declaration are never synthesized from recording-level data.
ALTER TABLE audio_assets ADD COLUMN legacy_source_provider TEXT
    CHECK (legacy_source_provider IS NULL OR legacy_source_provider IN ('youtube','soundcloud','hitmos_fm'));
WITH candidates AS (
    SELECT a.id,min(s.provider) AS provider
    FROM audio_assets a JOIN recording_sources s ON s.recording_id=a.recording_id
    JOIN storage_source_observations o ON o.source_id=s.id
    WHERE a.verification_state='verified' AND a.originating_source_id IS NULL
      AND json_extract(a.provenance,'$.origin.provider') IS NULL
      AND coalesce(json_extract(a.provenance,'$.downloaded_via'),'') NOT IN ('local_import','manual')
      AND coalesce(json_extract(a.provenance,'$.local_file'),0)=0
      AND abs(o.duration_ms-a.duration_ms)<=2000
    GROUP BY a.id HAVING count(DISTINCT s.provider)=1
)
UPDATE audio_assets AS a SET legacy_source_provider=c.provider
FROM candidates c WHERE a.id=c.id;
