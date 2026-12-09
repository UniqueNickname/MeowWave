CREATE TABLE metadata_provider_cache (
    provider TEXT NOT NULL CHECK (provider = 'musicbrainz'),
    cache_key TEXT NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(CAST(payload AS BLOB)) <= 2097152),
    observed_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL CHECK (expires_at >= observed_at),
    PRIMARY KEY (provider, cache_key)
) STRICT;
CREATE INDEX metadata_provider_cache_expiry_idx ON metadata_provider_cache (expires_at);

CREATE TABLE catalog_external_ids (
    provider TEXT NOT NULL CHECK (provider = 'musicbrainz'),
    entity_kind TEXT NOT NULL CHECK (entity_kind IN ('artist', 'recording', 'release_group', 'release')),
    external_id TEXT NOT NULL CHECK (length(external_id) = 36),
    artist_id TEXT REFERENCES artists(id),
    recording_id TEXT REFERENCES recordings(id),
    release_group_id TEXT REFERENCES release_groups(id),
    release_id TEXT REFERENCES releases(id),
    CHECK ((artist_id IS NOT NULL) + (recording_id IS NOT NULL) +
           (release_group_id IS NOT NULL) + (release_id IS NOT NULL) = 1),
    CHECK ((entity_kind = 'artist' AND artist_id IS NOT NULL) OR
           (entity_kind = 'recording' AND recording_id IS NOT NULL) OR
           (entity_kind = 'release_group' AND release_group_id IS NOT NULL) OR
           (entity_kind = 'release' AND release_id IS NOT NULL)),
    PRIMARY KEY (provider, entity_kind, external_id)
) STRICT;
CREATE UNIQUE INDEX catalog_external_artist_idx ON catalog_external_ids (provider, artist_id) WHERE artist_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_recording_idx ON catalog_external_ids (provider, recording_id) WHERE recording_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_group_idx ON catalog_external_ids (provider, release_group_id) WHERE release_group_id IS NOT NULL;
CREATE UNIQUE INDEX catalog_external_release_idx ON catalog_external_ids (provider, release_id) WHERE release_id IS NOT NULL;
