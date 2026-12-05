ALTER TABLE sync_snapshots ADD COLUMN include_availability INTEGER NOT NULL DEFAULT 0
    CHECK (include_availability IN (0, 1));
