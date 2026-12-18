-- Only observed canonical metadata is indexed here; no local snapshot rows.
CREATE TABLE catalog_isrc_evidence (
    evidence_id TEXT NOT NULL REFERENCES metadata_evidence(id) ON DELETE CASCADE,
    isrc TEXT NOT NULL,
    PRIMARY KEY (isrc, evidence_id)
) WITHOUT ROWID, STRICT;
CREATE INDEX catalog_isrc_evidence_owner_idx ON catalog_isrc_evidence(evidence_id);

CREATE VIEW catalog_isrc_observations AS
SELECT m.id AS evidence_id, upper(trim(j.value)) AS isrc
FROM metadata_evidence m
JOIN json_each(
    CASE WHEN m.field = 'isrc' AND json_type(m.value) = 'text' THEN json_array(json_extract(m.value, '$'))
         WHEN m.field = 'metadata' AND json_type(m.value, '$.isrcs') = 'array'
         THEN json_extract(m.value, '$.isrcs')
         ELSE '[]' END
) j
WHERE m.kind = 'recording' AND m.field IN ('isrc', 'metadata') AND j.type = 'text'
  AND length(trim(j.value)) = 12
  AND upper(trim(j.value)) GLOB '[A-Z][A-Z][A-Z0-9][A-Z0-9][A-Z0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]';

INSERT OR IGNORE INTO catalog_isrc_evidence SELECT evidence_id, isrc FROM catalog_isrc_observations;

CREATE TRIGGER catalog_isrc_after_insert AFTER INSERT ON metadata_evidence
WHEN new.kind = 'recording' AND new.field IN ('isrc','metadata')
BEGIN
    INSERT OR IGNORE INTO catalog_isrc_evidence
    SELECT evidence_id, isrc FROM catalog_isrc_observations WHERE evidence_id = new.id;
END;

CREATE TRIGGER catalog_isrc_after_update AFTER UPDATE OF kind, field, value ON metadata_evidence
WHEN old.kind = 'recording' OR new.kind = 'recording'
BEGIN
    DELETE FROM catalog_isrc_evidence WHERE evidence_id = old.id;
    INSERT OR IGNORE INTO catalog_isrc_evidence
    SELECT evidence_id, isrc FROM catalog_isrc_observations WHERE evidence_id = new.id;
END;

-- Scoped to artists of selectively materialized tracks. Never populated by snapshot import.
CREATE TABLE local_catalog_artist_ids (
    namespace TEXT NOT NULL CHECK (namespace = 'spotify'),
    external_id TEXT NOT NULL CHECK (length(external_id) = 22 AND external_id NOT GLOB '*[^A-Za-z0-9]*'),
    artist_id TEXT NOT NULL REFERENCES artists(id),
    PRIMARY KEY (namespace, external_id)
) WITHOUT ROWID, STRICT;
