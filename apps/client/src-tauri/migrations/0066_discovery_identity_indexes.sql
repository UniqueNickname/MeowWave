-- Exact local track aliases; no matching by display metadata.
CREATE INDEX cached_recording_discovery_identity
    ON cached_entities (json_extract(payload, '$.metadata.discovery_id'))
    WHERE kind = 'recording';
CREATE INDEX managed_audio_discovery_identity
    ON managed_audio (json_extract(catalog_payload, '$.metadata.discovery_id'));
CREATE INDEX observation_discovery_identity
    ON provider_observations (device_id, json_extract(display_metadata, '$.discovery_id'))
    WHERE recording_id IS NOT NULL;
CREATE INDEX hint_discovery_identity
    ON discovery_source_hints (CASE WHEN json_valid(candidate_key) THEN json_extract(candidate_key, '$[0]') END);
