-- Existing files deliberately remain unknown. Recording-level observations
-- cannot prove which bytes are still in a local asset.
ALTER TABLE managed_audio ADD COLUMN provenance TEXT
    CHECK (provenance IS NULL OR (length(provenance) <= 1024 AND json_valid(provenance)));
