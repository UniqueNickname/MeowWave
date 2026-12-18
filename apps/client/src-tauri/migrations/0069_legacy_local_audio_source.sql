-- Legacy evidence is presentation-only: it must not become a byte-level
-- origin, downloadable descriptor, or a report to another device.
ALTER TABLE managed_audio ADD COLUMN legacy_source_provider TEXT
    CHECK (legacy_source_provider IS NULL OR legacy_source_provider IN ('youtube','soundcloud','hitmos_fm'));
CREATE INDEX IF NOT EXISTS verified_catalog_sources_by_recording ON verified_catalog_sources(recording_id);
CREATE INDEX IF NOT EXISTS outbox_availability_entity ON outbox(entity_id,local_seq DESC)
    WHERE kind='availability';

WITH eligible AS MATERIALIZED (
    SELECT a.recording_id, a.duration_ms, a.catalog_payload
    FROM managed_audio a
    WHERE json_extract(a.provenance,'$.origin.provider') IS NULL
      AND coalesce(json_extract(a.provenance,'$.downloaded_via'),'') NOT IN ('local_import','manual')
), latest_report AS MATERIALIZED (
    SELECT substr(o.entity_id,38) AS recording_id, o.payload, o.state,
           row_number() OVER (PARTITION BY o.entity_id ORDER BY o.local_seq DESC) AS rank
    FROM outbox o JOIN eligible a ON a.recording_id=substr(o.entity_id,38)
    WHERE o.kind='availability' AND substr(o.entity_id,37,1)='/'
), evidence AS (
    SELECT a.recording_id, json_extract(r.payload,'$.download.provider') AS provider, 0 AS priority
    FROM eligible a JOIN latest_report r ON r.recording_id=a.recording_id
    WHERE r.rank=1 AND r.state<>'conflict' AND json_extract(r.payload,'$.state')='available'
      AND json_extract(r.payload,'$.download.provider') IN ('youtube','soundcloud','hitmos_fm')
      AND abs(json_extract(r.payload,'$.download.duration_ms')-a.duration_ms)<=2000
    UNION ALL
    SELECT a.recording_id,p.provider,1 AS priority
    FROM eligible a JOIN verified_catalog_sources p ON p.recording_id=a.recording_id
    WHERE a.catalog_payload IS NULL AND p.provider IN ('youtube','soundcloud','hitmos_fm')
      AND abs(p.duration_ms-a.duration_ms)<=2000
    UNION ALL
    SELECT a.recording_id,p.provider,2 AS priority
    FROM eligible a JOIN provider_observations p ON p.recording_id=a.recording_id
    WHERE a.catalog_payload IS NULL AND p.download_error IS NULL
      AND p.provider IN ('youtube','soundcloud','hitmos_fm')
      AND abs(coalesce(p.observed_duration_ms,json_extract(p.payload,'$.duration_ms'))-a.duration_ms)<=2000
), ranked AS (
    SELECT recording_id,provider,dense_rank() OVER (PARTITION BY recording_id ORDER BY priority) AS rank
    FROM evidence
), result AS (
    SELECT recording_id,min(provider) AS provider FROM ranked WHERE rank=1
    GROUP BY recording_id HAVING count(DISTINCT provider)=1
)
UPDATE managed_audio AS a SET legacy_source_provider=r.provider
FROM result r WHERE a.recording_id=r.recording_id;
