-- Presentation metadata belongs to the exact observed audio source.
-- Keep it separate from the server publication payload.
ALTER TABLE provider_observations ADD COLUMN display_metadata TEXT
    CHECK (display_metadata IS NULL OR (json_valid(display_metadata) AND length(CAST(display_metadata AS BLOB)) <= 8192));
ALTER TABLE provider_observations ADD COLUMN display_cover TEXT
    CHECK (display_cover IS NULL OR length(display_cover) <= 700000);
CREATE INDEX provider_observations_recording_display
    ON provider_observations(device_id, recording_id);
