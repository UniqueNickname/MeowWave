-- Keep the authoritative recording response with a manually imported managed file.
-- Normal sync projections take priority; no provider observation is invented.
ALTER TABLE managed_audio ADD COLUMN catalog_payload TEXT
    CHECK (catalog_payload IS NULL OR (json_valid(catalog_payload)
        AND json_extract(catalog_payload, '$.id') = recording_id));
