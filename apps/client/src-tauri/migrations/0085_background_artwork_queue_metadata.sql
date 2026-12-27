-- Display-only associations from exact source image bytes, not a title guess.
CREATE TABLE background_artwork_labels (
    source_digest TEXT NOT NULL CHECK(length(source_digest)=64),
    kind TEXT NOT NULL CHECK(kind IN ('recording','release','playlist')),
    entity_id TEXT NOT NULL,
    title TEXT NOT NULL,
    album TEXT,
    artist TEXT,
    PRIMARY KEY (source_digest,kind,entity_id)
) STRICT;
CREATE TABLE background_artwork_previews (
    source_digest TEXT PRIMARY KEY NOT NULL CHECK(length(source_digest)=64),
    bytes BLOB NOT NULL CHECK(length(bytes) BETWEEN 1 AND 32768)
) STRICT;
CREATE TABLE background_artwork_label_scan (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    cursor TEXT NOT NULL,
    next_scan INTEGER NOT NULL DEFAULT 0
) STRICT;
INSERT INTO background_artwork_label_scan VALUES(1,'',0);
