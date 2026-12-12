ALTER TABLE recommendation_run_items ADD COLUMN release_id TEXT REFERENCES releases(id);
ALTER TABLE recommendation_run_items ADD COLUMN home_position INTEGER CHECK (home_position >= 0);

CREATE UNIQUE INDEX recommendation_run_items_home_idx
    ON recommendation_run_items(run_id, home_position) WHERE home_position IS NOT NULL;
CREATE INDEX recommendation_release_window_idx
    ON release_groups(first_date, id) WHERE date_precision = 'day';

CREATE TABLE recommendation_release_artist_refresh (
    artist_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    refresh_after INTEGER NOT NULL
) STRICT;
