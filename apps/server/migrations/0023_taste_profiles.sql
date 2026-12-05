CREATE TABLE taste_like_revisions (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id),
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;

INSERT INTO taste_like_revisions (user_id, revision)
SELECT DISTINCT user_id, 1 FROM likes WHERE active = 1;

CREATE TRIGGER taste_like_insert AFTER INSERT ON likes WHEN NEW.active = 1
BEGIN
    INSERT INTO taste_like_revisions (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT (user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_like_update AFTER UPDATE OF active ON likes WHEN OLD.active <> NEW.active
BEGIN
    INSERT INTO taste_like_revisions (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT (user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_like_delete AFTER DELETE ON likes WHEN OLD.active = 1
BEGIN
    INSERT INTO taste_like_revisions (user_id, revision) VALUES (OLD.user_id, 1)
    ON CONFLICT (user_id) DO UPDATE SET revision = revision + 1;
END;

DROP TRIGGER listening_credit_update;
CREATE TRIGGER listening_credit_update AFTER UPDATE OF recording_id, artist_id, role ON recording_credits
WHEN OLD.recording_id <> NEW.recording_id OR OLD.artist_id <> NEW.artist_id
     OR (OLD.role = 'credited') <> (NEW.role = 'credited')
BEGIN
    UPDATE listening_credit_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TABLE taste_profiles (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id),
    version INTEGER NOT NULL CHECK (version > 0),
    source_watermark INTEGER NOT NULL CHECK (source_watermark >= 0),
    credit_revision INTEGER NOT NULL CHECK (credit_revision >= 0),
    config_version TEXT NOT NULL,
    profile TEXT NOT NULL CHECK (json_valid(profile) AND json_type(profile) = 'object'),
    updated_at INTEGER NOT NULL,
    valid_until INTEGER NOT NULL CHECK (valid_until > updated_at)
) STRICT;
