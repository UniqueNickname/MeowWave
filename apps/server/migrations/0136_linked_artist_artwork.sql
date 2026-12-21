-- References only. Verified custom bytes are stored on a paired Storage node.
CREATE TABLE catalog_artist_artwork_overrides_new (
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('artist','release','recording')),
    entity_id TEXT NOT NULL,
    artist_id TEXT REFERENCES artists(id) ON DELETE CASCADE,
    release_id TEXT REFERENCES releases(id) ON DELETE CASCADE,
    recording_id TEXT REFERENCES recordings(id) ON DELETE CASCADE,
    source TEXT CHECK (source IN ('caa_edition','caa_group','deezer_edition','deezer_artist','bandcamp_artist','monochrome_artist','netease_artist','upload')),
    external_id TEXT,
    remote_url TEXT,
    asset_id TEXT REFERENCES artwork_assets(id),
    locked INTEGER NOT NULL CHECK (locked IN (0,1)),
    revision INTEGER NOT NULL CHECK (revision > 0),
    PRIMARY KEY (entity_kind,entity_id),
    CHECK ((entity_kind='artist' AND artist_id IS NOT NULL AND artist_id=entity_id AND release_id IS NULL AND recording_id IS NULL)
        OR (entity_kind='release' AND release_id IS NOT NULL AND release_id=entity_id AND artist_id IS NULL AND recording_id IS NULL)
        OR (entity_kind='recording' AND recording_id IS NOT NULL AND recording_id=entity_id AND artist_id IS NULL AND release_id IS NULL)),
    CHECK (CASE
        WHEN source IS NULL THEN external_id IS NULL AND remote_url IS NULL AND asset_id IS NULL
        WHEN source='upload' THEN external_id IS NULL AND remote_url IS NULL AND asset_id IS NOT NULL
        WHEN source IN ('caa_edition','caa_group') THEN entity_kind='release'
            AND external_id IS NOT NULL AND remote_url IS NULL AND asset_id IS NULL
        ELSE ((source IN ('deezer_artist','bandcamp_artist','monochrome_artist','netease_artist') AND entity_kind='artist') OR
              (source='deezer_edition' AND entity_kind='release'))
            AND external_id IS NOT NULL AND remote_url IS NOT NULL AND asset_id IS NULL
    END)
) STRICT;

INSERT INTO catalog_artist_artwork_overrides_new
    (entity_kind,entity_id,artist_id,release_id,recording_id,source,external_id,remote_url,asset_id,locked,revision)
    SELECT entity_kind,entity_id,artist_id,release_id,recording_id,source,external_id,remote_url,asset_id,locked,revision
    FROM catalog_artwork_overrides;
DROP TABLE catalog_artwork_overrides;
ALTER TABLE catalog_artist_artwork_overrides_new RENAME TO catalog_artwork_overrides;
