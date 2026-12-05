CREATE TABLE listening_credit_revision (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision >= 0)
) STRICT;

INSERT INTO listening_credit_revision (singleton, revision) VALUES (1, 0);

CREATE TRIGGER listening_credit_insert AFTER INSERT ON recording_credits
BEGIN
    UPDATE listening_credit_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER listening_credit_update AFTER UPDATE OF recording_id, artist_id ON recording_credits
WHEN OLD.recording_id <> NEW.recording_id OR OLD.artist_id <> NEW.artist_id
BEGIN
    UPDATE listening_credit_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER listening_credit_delete AFTER DELETE ON recording_credits
BEGIN
    UPDATE listening_credit_revision SET revision = revision + 1 WHERE singleton = 1;
END;
