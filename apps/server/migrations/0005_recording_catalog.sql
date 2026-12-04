CREATE TABLE works (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE artists (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    sort_key TEXT NOT NULL,
    country TEXT,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX artists_sort_idx ON artists (sort_key, id);

CREATE TABLE recordings (
    id TEXT PRIMARY KEY NOT NULL,
    work_id TEXT REFERENCES works (id),
    title TEXT NOT NULL,
    sort_key TEXT NOT NULL,
    duration_ms INTEGER CHECK (duration_ms > 0),
    version_kind TEXT NOT NULL,
    explicit INTEGER CHECK (explicit IN (0, 1)),
    added_at INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    merged_to TEXT REFERENCES recordings (id) CHECK (merged_to <> id)
) STRICT;
CREATE INDEX recordings_work_idx ON recordings (work_id);
CREATE INDEX recordings_merge_idx ON recordings (merged_to);
CREATE INDEX recordings_recent_idx ON recordings (added_at DESC, id DESC) WHERE merged_to IS NULL;
CREATE INDEX recordings_title_idx ON recordings (sort_key, id) WHERE merged_to IS NULL;

CREATE TABLE recording_credits (
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    position INTEGER NOT NULL CHECK (position >= 0),
    artist_id TEXT NOT NULL REFERENCES artists (id),
    role TEXT NOT NULL,
    PRIMARY KEY (recording_id, position)
) STRICT;
CREATE INDEX recording_credits_artist_idx ON recording_credits (artist_id);

CREATE TABLE names (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    value TEXT NOT NULL,
    search_key TEXT NOT NULL,
    language TEXT,
    name_kind TEXT NOT NULL,
    origin TEXT NOT NULL,
    UNIQUE (kind, entity_id, search_key, name_kind)
) STRICT;
