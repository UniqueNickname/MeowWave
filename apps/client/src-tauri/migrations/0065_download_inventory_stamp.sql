-- Random transactional token does not collide with a divergent profile restore.
CREATE TABLE download_inventory_stamp (
    singleton INTEGER PRIMARY KEY CHECK (singleton=1),
    token TEXT NOT NULL CHECK (length(token)=32)
) STRICT;
INSERT INTO download_inventory_stamp VALUES (1, lower(hex(randomblob(16))));

CREATE INDEX inventory_managed_order ON managed_audio (saved_at DESC, recording_id);

CREATE INDEX inventory_hint_source ON discovery_source_hints (
    json_extract(payload,'$.provider'), json_extract(payload,'$.external_id'), observed_at DESC
);

CREATE TRIGGER stamp_managed_audio_insert AFTER INSERT ON managed_audio
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_managed_audio_update AFTER UPDATE ON managed_audio
WHEN (OLD.asset_id IS NOT NEW.asset_id OR OLD.recording_id IS NOT NEW.recording_id OR OLD.relative_path IS NOT NEW.relative_path OR OLD.extension IS NOT NEW.extension OR OLD.size_bytes IS NOT NEW.size_bytes OR OLD.sha256 IS NOT NEW.sha256 OR OLD.saved_at IS NOT NEW.saved_at OR OLD.title IS NOT NEW.title OR OLD.duration_ms IS NOT NEW.duration_ms OR OLD.catalog_payload IS NOT NEW.catalog_payload)
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_managed_audio_delete AFTER DELETE ON managed_audio
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_local_audio_directory_insert AFTER INSERT ON local_audio_directory
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_local_audio_directory_update AFTER UPDATE ON local_audio_directory
WHEN (OLD.root IS NOT NEW.root OR OLD.layout IS NOT NEW.layout)
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_local_audio_directory_delete AFTER DELETE ON local_audio_directory
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_cached_entities_insert AFTER INSERT ON cached_entities
WHEN (NEW.kind IN ('recording', 'recording_redirect', 'release'))
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_cached_entities_update AFTER UPDATE ON cached_entities
WHEN (NEW.kind IN ('recording', 'recording_redirect', 'release') OR OLD.kind IN ('recording', 'recording_redirect', 'release')) AND (OLD.kind IS NOT NEW.kind OR OLD.entity_id IS NOT NEW.entity_id OR OLD.payload IS NOT NEW.payload)
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_cached_entities_delete AFTER DELETE ON cached_entities
WHEN (OLD.kind IN ('recording', 'recording_redirect', 'release'))
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_provider_observations_insert AFTER INSERT ON provider_observations
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_provider_observations_update AFTER UPDATE ON provider_observations
WHEN (OLD.device_id IS NOT NEW.device_id OR OLD.provider IS NOT NEW.provider OR OLD.external_key IS NOT NEW.external_key OR OLD.recording_id IS NOT NEW.recording_id OR OLD.operation_id IS NOT NEW.operation_id OR OLD.display_metadata IS NOT NEW.display_metadata OR OLD.payload IS NOT NEW.payload OR OLD.observed_duration_ms IS NOT NEW.observed_duration_ms)
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_provider_observations_delete AFTER DELETE ON provider_observations
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_discovery_source_hints_insert AFTER INSERT ON discovery_source_hints
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_discovery_source_hints_update AFTER UPDATE ON discovery_source_hints
WHEN (OLD.payload IS NOT NEW.payload OR OLD.candidate_key IS NOT NEW.candidate_key OR OLD.observed_at IS NOT NEW.observed_at)
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;

CREATE TRIGGER stamp_discovery_source_hints_delete AFTER DELETE ON discovery_source_hints
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;
