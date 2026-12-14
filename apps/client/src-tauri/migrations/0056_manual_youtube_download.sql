ALTER TABLE provider_observations ADD COLUMN manual_youtube INTEGER NOT NULL DEFAULT 0 CHECK (manual_youtube IN (0, 1));
