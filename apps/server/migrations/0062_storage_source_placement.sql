-- Display placement hints attached to successful exact source observations.
ALTER TABLE storage_source_observations ADD COLUMN placement TEXT
    CHECK (placement IS NULL OR json_valid(placement));
