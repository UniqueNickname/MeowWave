-- Preserve managed audio, catalog payloads, retention and analysis while adding legacy formats.
DROP TRIGGER managed_retention_replace;
DROP TRIGGER managed_retention_delete;
DROP TRIGGER managed_retention_outbox_insert;
DROP TRIGGER managed_retention_outbox_update;
DROP TRIGGER managed_retention_outbox_delete;

CREATE TEMP TABLE saved_managed_retention AS SELECT * FROM managed_retention;
CREATE TEMP TABLE saved_local_embedding_analysis AS SELECT * FROM local_embedding_analysis;
DROP TABLE managed_retention;
DROP TABLE local_embedding_analysis;

CREATE TABLE managed_audio_new (
    recording_id TEXT PRIMARY KEY NOT NULL,
    asset_id TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
    sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
    duration_ms INTEGER NOT NULL CHECK (duration_ms > 0),
    saved_at INTEGER NOT NULL,
    extension TEXT NOT NULL DEFAULT 'm4a' CHECK (extension IN ('m4a', 'mp3', 'flac', 'wav', 'aac', 'ogg', 'opus')),
    relative_path TEXT NOT NULL DEFAULT '' CHECK (length(relative_path) > 0),
    catalog_payload TEXT CHECK (catalog_payload IS NULL OR (json_valid(catalog_payload)
        AND json_extract(catalog_payload, '$.id') = recording_id))
) STRICT;
INSERT INTO managed_audio_new
    (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, catalog_payload)
SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, catalog_payload
FROM managed_audio;
DROP TABLE managed_audio;
ALTER TABLE managed_audio_new RENAME TO managed_audio;
CREATE UNIQUE INDEX managed_audio_relative_path ON managed_audio(relative_path COLLATE NOCASE);

CREATE TABLE managed_retention (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES managed_audio (recording_id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    unprotected_since_ms INTEGER NOT NULL,
    observed_at_ms INTEGER NOT NULL,
    local_observed_at_ms INTEGER NOT NULL
) STRICT;
INSERT INTO managed_retention SELECT * FROM saved_managed_retention;
DROP TABLE saved_managed_retention;

CREATE TABLE local_embedding_analysis (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES managed_audio(recording_id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    complete INTEGER NOT NULL CHECK (complete IN (0, 1)),
    retry_after INTEGER NOT NULL,
    PRIMARY KEY (device_id, recording_id, model_key)
) STRICT;
INSERT INTO local_embedding_analysis SELECT * FROM saved_local_embedding_analysis;
DROP TABLE saved_local_embedding_analysis;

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
