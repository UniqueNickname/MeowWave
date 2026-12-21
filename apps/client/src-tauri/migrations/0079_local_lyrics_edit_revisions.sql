-- Private profile-local lyric overrides. This journal never rewrites an original.
CREATE TABLE local_lyrics_edit_revisions (
    scope_key TEXT NOT NULL CHECK(length(scope_key) = 64),
    revision INTEGER NOT NULL CHECK(revision >= 1),
    recording_id TEXT NOT NULL CHECK(length(recording_id) = 36),
    audio_hash TEXT NOT NULL CHECK(length(audio_hash) = 64),
    variant_hash TEXT NOT NULL CHECK(length(variant_hash) = 64),
    source TEXT NOT NULL CHECK(source IN ('lrclib', 'local_alignment')),
    line_count INTEGER NOT NULL CHECK(line_count BETWEEN 1 AND 5000),
    offset_ms INTEGER NOT NULL CHECK(offset_ms BETWEEN -5000 AND 5000 AND offset_ms % 100 = 0),
    lines_json TEXT CHECK(lines_json IS NULL OR length(CAST(lines_json AS BLOB)) <= 65536),
    parent_digest TEXT CHECK(parent_digest IS NULL OR length(parent_digest) = 64),
    digest TEXT NOT NULL CHECK(length(digest) = 64),
    PRIMARY KEY (scope_key, revision),
    CHECK((revision = 1) = (parent_digest IS NULL))
) STRICT;
