CREATE TABLE metadata_evidence (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    field TEXT NOT NULL,
    value TEXT NOT NULL CHECK (json_valid(value)),
    origin TEXT NOT NULL,
    confidence REAL NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    observed_at INTEGER NOT NULL,
    locked_by TEXT REFERENCES users (id)
) STRICT;
CREATE INDEX metadata_evidence_entity_idx ON metadata_evidence (kind, entity_id, field);
CREATE INDEX metadata_evidence_lock_idx ON metadata_evidence (locked_by);

CREATE TABLE recording_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
CREATE INDEX recording_receipts_recording_idx ON recording_receipts (recording_id);
