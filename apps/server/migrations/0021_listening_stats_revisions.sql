CREATE TABLE listening_stats_revisions (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id),
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;

INSERT INTO listening_stats_revisions (user_id, revision)
SELECT DISTINCT user_id, 1 FROM listening_events;

CREATE TRIGGER listening_stats_event AFTER INSERT ON listening_events
BEGIN
    INSERT INTO listening_stats_revisions (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT (user_id) DO UPDATE SET revision = revision + 1;
END;
