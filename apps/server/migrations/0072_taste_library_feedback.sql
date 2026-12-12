CREATE TABLE taste_recording_feedback (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, recording_id)
) STRICT;

INSERT INTO taste_like_revisions (user_id, revision)
SELECT user_id, 1 FROM saved_albums WHERE active = 1
UNION
SELECT user_id, 1 FROM followed_artists WHERE active = 1
ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;

CREATE TRIGGER taste_album_insert AFTER INSERT ON saved_albums WHEN NEW.active = 1
BEGIN
    INSERT INTO taste_like_revisions VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_album_update AFTER UPDATE OF active ON saved_albums WHEN OLD.active <> NEW.active
BEGIN
    INSERT INTO taste_like_revisions VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_artist_insert AFTER INSERT ON followed_artists WHEN NEW.active = 1
BEGIN
    INSERT INTO taste_like_revisions VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_artist_update AFTER UPDATE OF active ON followed_artists WHEN OLD.active <> NEW.active
BEGIN
    INSERT INTO taste_like_revisions VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_feedback_insert AFTER INSERT ON taste_recording_feedback
BEGIN
    INSERT INTO taste_like_revisions VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER taste_feedback_delete AFTER DELETE ON taste_recording_feedback
WHEN EXISTS (SELECT 1 FROM users WHERE id = OLD.user_id)
BEGIN
    INSERT INTO taste_like_revisions VALUES (OLD.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;
