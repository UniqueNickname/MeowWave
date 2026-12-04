CREATE TABLE cached_entities (
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    PRIMARY KEY (kind, entity_id)
) STRICT;

CREATE TABLE sync_state (
    scope TEXT PRIMARY KEY NOT NULL,
    cursor TEXT NOT NULL,
    written_at INTEGER NOT NULL
) STRICT;
