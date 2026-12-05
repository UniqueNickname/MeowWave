DROP INDEX playback_attempts_owner_started;
CREATE INDEX playback_attempts_owner_started
    ON playback_attempts (user_id, started_at DESC, device_id DESC, attempt_id DESC);

CREATE TABLE listening_history_revisions (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id),
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;

INSERT INTO listening_history_revisions (user_id, revision)
SELECT DISTINCT user_id, 1 FROM playback_attempts;

CREATE TRIGGER listening_history_insert AFTER INSERT ON playback_attempts
BEGIN
    INSERT INTO listening_history_revisions (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT (user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER listening_history_move AFTER UPDATE OF started_at ON playback_attempts
WHEN OLD.started_at <> NEW.started_at
BEGIN
    UPDATE listening_history_revisions SET revision = revision + 1 WHERE user_id = NEW.user_id;
END;

CREATE TRIGGER listening_history_delete AFTER DELETE ON playback_attempts
BEGIN
    UPDATE listening_history_revisions SET revision = revision + 1 WHERE user_id = OLD.user_id;
END;
