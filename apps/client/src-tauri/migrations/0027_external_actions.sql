ALTER TABLE provider_observations ADD COLUMN like_op TEXT;
ALTER TABLE provider_observations ADD COLUMN download_requested INTEGER NOT NULL DEFAULT 0 CHECK (download_requested IN (0, 1));
ALTER TABLE provider_observations ADD COLUMN download_after INTEGER NOT NULL DEFAULT 0;
