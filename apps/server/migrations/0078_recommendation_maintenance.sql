CREATE TABLE recommendation_release_revision (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision >= 0)
) STRICT;

INSERT INTO recommendation_release_revision VALUES (1, 0);

ALTER TABLE recommendation_runs ADD COLUMN release_catalog_revision INTEGER;

CREATE TRIGGER recommendation_release_group_dates
AFTER UPDATE OF first_date, date_precision ON release_groups
WHEN (OLD.first_date IS NOT NEW.first_date OR OLD.date_precision <> NEW.date_precision)
  AND (OLD.first_date BETWEEN date('now', '-8 days') AND date('now', '+1 day')
       OR NEW.first_date BETWEEN date('now', '-8 days') AND date('now', '+1 day'))
BEGIN
    UPDATE recommendation_release_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER recommendation_release_first_track
AFTER INSERT ON release_tracks
WHEN EXISTS (
    SELECT 1 FROM releases r JOIN release_groups g ON r.group_id = g.id
    WHERE r.id = NEW.release_id AND g.date_precision = 'day'
      AND g.first_date BETWEEN date('now', '-8 days') AND date('now', '+1 day')
) AND NOT EXISTS (
    SELECT 1 FROM release_tracks t
    WHERE t.release_id = NEW.release_id AND (t.disc <> NEW.disc OR t.position <> NEW.position)
)
BEGIN
    UPDATE recommendation_release_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE INDEX recommendation_stream_expiry_idx ON recommendation_streams(expires_at, id);
