ALTER TABLE sync_state ADD COLUMN include_releases INTEGER NOT NULL DEFAULT 0 CHECK (include_releases IN (0, 1));
