-- An exhausted original acquisition waits on new evidence, not a timer.
-- Keep it an active intent (retry status) so reconnect/catch-up cannot clone it.
ALTER TABLE storage_jobs ADD COLUMN waiting_for_source INTEGER NOT NULL DEFAULT 0
    CHECK (waiting_for_source IN (0,1));

-- Recover only terminal old SOURCE_UNAVAILABLE jobs, not pending transient
-- failures or explicit source selections. Preserve job IDs/report receipts.
UPDATE storage_jobs AS j
SET status='retry',attempt=0,next_attempt_at=0,error_code='WAITING_FOR_SOURCE',
    waiting_for_source=1,history_hidden=0
WHERE j.kind IN ('resolve','audio') AND j.quality_profile='original'
    AND j.manual_youtube_id IS NULL AND j.status='failed'
    AND j.error_code='SOURCE_UNAVAILABLE'
    AND EXISTS (SELECT 1 FROM storage_authorized_audio a WHERE a.recording_id=j.recording_id)
    AND NOT EXISTS (SELECT 1 FROM storage_jobs k WHERE k.recording_id=j.recording_id
        AND k.kind IN ('resolve','audio') AND k.quality_profile='original'
        AND (k.status IN ('queued','retry','running') OR k.error_code='OWNER_CANCELLED'
             OR (k.created_at,k.id)>(j.created_at,j.id)))
    AND NOT EXISTS (
        WITH RECURSIVE linked(id) AS (
            SELECT j.recording_id UNION SELECT r.id FROM recordings r
            JOIN linked l ON r.merged_to=l.id
        )
        SELECT 1 FROM recording_sources s JOIN linked l ON l.id=s.recording_id
    );

CREATE INDEX storage_jobs_recording_history
    ON storage_jobs(recording_id,quality_profile,created_at,id) WHERE recording_id IS NOT NULL;
CREATE INDEX storage_jobs_release_history
    ON storage_jobs(release_id,quality_profile,created_at,id) WHERE release_id IS NOT NULL;

-- Historical reports remain durable. A superseded failure no longer takes
-- space in the owner queue or its failed counter; later attempts remain visible.
CREATE VIEW storage_visible_jobs AS
SELECT j.* FROM storage_jobs j
WHERE j.history_hidden=0 AND NOT (
    j.status='failed' AND EXISTS (
        SELECT 1 FROM storage_jobs k
        WHERE k.quality_profile=j.quality_profile
          AND ((j.kind IN ('resolve','audio') AND k.kind IN ('resolve','audio')
                AND k.recording_id=j.recording_id)
            OR (j.kind='artwork' AND k.kind='artwork' AND k.release_id=j.release_id))
          AND (k.created_at,k.id)>(j.created_at,j.id)
    )
);
