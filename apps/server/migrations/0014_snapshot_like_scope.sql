ALTER TABLE sync_snapshots ADD COLUMN include_likes INTEGER NOT NULL DEFAULT 0
    CHECK (include_likes IN (0, 1));
