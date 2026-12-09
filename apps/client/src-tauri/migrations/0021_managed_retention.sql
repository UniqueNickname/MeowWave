CREATE TABLE managed_retention (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES managed_audio (recording_id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    unprotected_since_ms INTEGER NOT NULL,
    observed_at_ms INTEGER NOT NULL,
    local_observed_at_ms INTEGER NOT NULL
) STRICT;

CREATE TABLE managed_maintenance (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    after_recording TEXT NOT NULL
) STRICT;

INSERT INTO managed_maintenance VALUES (1, '');

CREATE TRIGGER managed_retention_replace AFTER UPDATE OF asset_id ON managed_audio
WHEN OLD.asset_id IS NOT NEW.asset_id
BEGIN
    DELETE FROM managed_retention WHERE recording_id = NEW.recording_id;
END;

CREATE TRIGGER managed_retention_delete AFTER DELETE ON managed_audio
BEGIN
    DELETE FROM managed_retention WHERE recording_id = OLD.recording_id;
END;

-- Any unconfirmed collection change can introduce a reason, including one that
-- is subsequently removed offline before the server sees it.
CREATE TRIGGER managed_retention_outbox_insert AFTER INSERT ON outbox
WHEN NEW.kind = 'like' OR NEW.kind GLOB 'playlist*'
BEGIN
    DELETE FROM managed_retention;
END;

CREATE TRIGGER managed_retention_outbox_update AFTER UPDATE ON outbox
WHEN OLD.kind = 'like' OR OLD.kind GLOB 'playlist*'
  OR NEW.kind = 'like' OR NEW.kind GLOB 'playlist*'
BEGIN
    DELETE FROM managed_retention;
END;

CREATE TRIGGER managed_retention_outbox_delete AFTER DELETE ON outbox
WHEN OLD.kind = 'like' OR OLD.kind GLOB 'playlist*'
BEGIN
    DELETE FROM managed_retention;
END;
