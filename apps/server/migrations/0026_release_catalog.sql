CREATE TABLE release_groups (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    sort_key TEXT NOT NULL,
    type TEXT NOT NULL CHECK (type IN ('single', 'ep', 'album', 'other')),
    first_date TEXT CHECK (first_date IS NULL OR first_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    date_precision TEXT NOT NULL CHECK (date_precision IN ('day', 'month', 'year', 'unknown')),
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX release_groups_sort_idx ON release_groups (sort_key, id);
CREATE INDEX release_groups_date_idx ON release_groups (first_date, type);

CREATE TABLE releases (
    id TEXT PRIMARY KEY NOT NULL,
    group_id TEXT NOT NULL REFERENCES release_groups (id),
    title TEXT NOT NULL,
    release_date TEXT CHECK (release_date IS NULL OR release_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    date_precision TEXT NOT NULL CHECK (date_precision IN ('day', 'month', 'year', 'unknown')),
    territory TEXT,
    cover_ref TEXT,
    revision INTEGER NOT NULL CHECK (revision >= 1)
) STRICT;
CREATE INDEX releases_group_idx ON releases (group_id, release_date);

CREATE TABLE release_tracks (
    release_id TEXT NOT NULL REFERENCES releases (id),
    disc INTEGER NOT NULL CHECK (disc >= 1),
    position INTEGER NOT NULL CHECK (position >= 1),
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    PRIMARY KEY (release_id, disc, position)
) STRICT;
CREATE INDEX release_tracks_recording_idx ON release_tracks (recording_id);
