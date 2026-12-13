-- Keep the last bounded failure reason alongside the durable retry state.
ALTER TABLE lyrics_checks ADD COLUMN last_error TEXT;
ALTER TABLE lyrics_checks ADD COLUMN checked_at INTEGER NOT NULL DEFAULT 0;
