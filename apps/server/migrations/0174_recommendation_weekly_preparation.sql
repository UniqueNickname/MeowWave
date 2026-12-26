-- Weekly releases have their own civil-day slot and manual generations.
-- Reserve external work durably before I/O, independently of daily mixes.
CREATE TABLE recommendation_weekly_preparation (
    slot TEXT NOT NULL,
    request_key TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER,
    PRIMARY KEY (slot, request_key)
) STRICT;

-- A manual refresh may recheck successful earlier scans, but must respect
-- provider failures and avoid scanning the same seed twice in its own pass.
ALTER TABLE recommendation_release_artist_refresh ADD COLUMN last_attempt_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE recommendation_release_artist_refresh ADD COLUMN last_complete INTEGER NOT NULL DEFAULT 0 CHECK (last_complete IN (0,1));
ALTER TABLE recommendation_deezer_release_refresh ADD COLUMN last_attempt_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE recommendation_deezer_release_refresh ADD COLUMN last_complete INTEGER NOT NULL DEFAULT 0 CHECK (last_complete IN (0,1));

-- Legacy scans were tied to the daily mix and may have checked yesterday's
-- window. Invalidate those cursors once, not the previously published runs.
UPDATE recommendation_release_artist_refresh SET refresh_after=0;
UPDATE recommendation_deezer_release_refresh SET refresh_after=0;
