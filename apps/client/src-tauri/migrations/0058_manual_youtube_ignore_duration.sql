ALTER TABLE provider_observations ADD COLUMN ignore_duration INTEGER NOT NULL DEFAULT 0 CHECK (ignore_duration IN (0, 1));
