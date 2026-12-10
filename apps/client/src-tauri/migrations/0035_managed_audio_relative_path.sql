-- Development-only reset of the download registry. No audio files are moved.
DELETE FROM managed_retention;
DELETE FROM managed_audio;
ALTER TABLE managed_audio ADD COLUMN relative_path TEXT NOT NULL DEFAULT ''
    CHECK (length(relative_path) > 0);
CREATE UNIQUE INDEX managed_audio_relative_path ON managed_audio(relative_path COLLATE NOCASE);
