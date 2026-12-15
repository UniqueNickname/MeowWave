ALTER TABLE auto_download_policy
    ADD COLUMN auto_cleanup_enabled INTEGER NOT NULL DEFAULT 1 CHECK (auto_cleanup_enabled IN (0, 1));
