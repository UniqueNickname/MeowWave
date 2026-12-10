ALTER TABLE provider_observations ADD COLUMN observed_duration_ms INTEGER CHECK (observed_duration_ms BETWEEN 1 AND 1200000);
ALTER TABLE local_audio_directory ADD COLUMN layout INTEGER NOT NULL DEFAULT 0 CHECK (layout IN (0,1,2));
