-- A change of protection evidence invalidates previous observations.
CREATE TABLE storage_user_revision (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision > 0)
) STRICT;

CREATE TABLE storage_catalog_revision (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    revision INTEGER NOT NULL CHECK (revision >= 0)
) STRICT;

INSERT INTO storage_catalog_revision VALUES (1, 0);

CREATE TRIGGER storage_likes_insert AFTER INSERT ON likes
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_likes_active AFTER UPDATE OF active ON likes
WHEN NEW.active IS NOT OLD.active
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_likes_delete AFTER DELETE ON likes
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (OLD.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_albums_insert AFTER INSERT ON saved_albums
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_albums_active AFTER UPDATE OF active ON saved_albums
WHEN NEW.active IS NOT OLD.active
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_albums_delete AFTER DELETE ON saved_albums
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (OLD.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_items_insert AFTER INSERT ON playlist_items
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_items_update AFTER UPDATE OF deleted_at, recording_id, playlist_id ON playlist_items
WHEN NEW.deleted_at IS NOT OLD.deleted_at OR NEW.recording_id IS NOT OLD.recording_id OR NEW.playlist_id IS NOT OLD.playlist_id
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_items_delete AFTER DELETE ON playlist_items
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (OLD.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_playlists_deleted AFTER UPDATE OF deleted_at ON playlists
WHEN NEW.deleted_at IS NOT OLD.deleted_at
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (NEW.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_playlists_delete AFTER DELETE ON playlists
BEGIN
    INSERT INTO storage_user_revision (user_id, revision) VALUES (OLD.user_id, 1)
    ON CONFLICT(user_id) DO UPDATE SET revision = revision + 1;
END;

CREATE TRIGGER storage_redirect_insert AFTER INSERT ON recordings
WHEN NEW.merged_to IS NOT NULL
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER storage_redirect_update AFTER UPDATE OF merged_to ON recordings
WHEN NEW.merged_to IS NOT OLD.merged_to
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER storage_release_track_insert AFTER INSERT ON release_tracks
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER storage_release_track_update AFTER UPDATE OF recording_id, release_id ON release_tracks
WHEN NEW.recording_id IS NOT OLD.recording_id OR NEW.release_id IS NOT OLD.release_id
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER storage_release_track_delete AFTER DELETE ON release_tracks
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;

CREATE TRIGGER storage_release_group_update AFTER UPDATE OF group_id ON releases
WHEN NEW.group_id IS NOT OLD.group_id
BEGIN
    UPDATE storage_catalog_revision SET revision = revision + 1 WHERE singleton = 1;
END;
