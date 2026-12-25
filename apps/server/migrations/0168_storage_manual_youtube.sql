-- A deliberate desktop selection belongs to a specific original job.
-- It is not a trusted global descriptor until a fenced worker verifies media.
ALTER TABLE storage_jobs ADD COLUMN manual_youtube_id TEXT;
ALTER TABLE storage_jobs ADD COLUMN manual_ignore_duration INTEGER NOT NULL DEFAULT 0
    CHECK (manual_ignore_duration IN (0,1));
