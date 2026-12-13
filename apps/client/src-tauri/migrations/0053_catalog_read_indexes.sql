-- Accelerate canonical alias and presentation lookups used by catalog and artwork.
CREATE INDEX IF NOT EXISTS idx_cached_recording_redirect_target
    ON cached_entities (json_extract(payload, '$.recording_id'))
    WHERE kind = 'recording_redirect';
CREATE INDEX IF NOT EXISTS idx_observations_recording_display
    ON provider_observations (device_id, recording_id)
    WHERE display_metadata IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_observations_artwork_url
    ON provider_observations (device_id, json_extract(display_metadata, '$.artwork_url'));
CREATE INDEX IF NOT EXISTS idx_observations_artist_artwork_url
    ON provider_observations (device_id, json_extract(display_metadata, '$.artist_artwork_url'));
