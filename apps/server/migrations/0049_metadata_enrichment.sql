CREATE TABLE metadata_enrichment (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id),
    status TEXT NOT NULL CHECK (status IN ('pending','review','unmatched','failed','verified')),
    attempt INTEGER NOT NULL CHECK (attempt >= 0),
    next_attempt_at INTEGER NOT NULL,
    observed_revision INTEGER NOT NULL CHECK (observed_revision >= 1),
    observed_at INTEGER,
    candidates TEXT CHECK (candidates IS NULL OR (json_valid(candidates) AND length(CAST(candidates AS BLOB)) <= 262144))
) STRICT;
CREATE INDEX metadata_enrichment_due ON metadata_enrichment (status, next_attempt_at);
INSERT INTO metadata_enrichment (recording_id,status,attempt,next_attempt_at,observed_revision)
SELECT r.id,'pending',0,0,r.revision FROM recordings r
WHERE r.merged_to IS NULL
AND EXISTS (SELECT 1 FROM recording_sources s WHERE s.recording_id=r.id)
AND NOT EXISTS (SELECT 1 FROM catalog_external_ids e WHERE e.recording_id=r.id);
