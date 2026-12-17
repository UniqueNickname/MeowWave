-- Additive, nullable source metadata. Existing originating_source_id remains
-- valid for old verified assets; no inference from the last playable source.
ALTER TABLE audio_assets ADD COLUMN provenance TEXT
    CHECK (provenance IS NULL OR (length(provenance) <= 1024 AND json_valid(provenance)));
ALTER TABLE storage_client_upload_leases ADD COLUMN audio_origin TEXT
    CHECK (audio_origin IS NULL OR (length(audio_origin) <= 768 AND json_valid(audio_origin)));
