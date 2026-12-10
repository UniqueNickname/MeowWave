-- Null means the original flat UUID filename; existing downloads are not moved.
ALTER TABLE managed_audio ADD COLUMN relative_path TEXT;
CREATE UNIQUE INDEX managed_audio_relative_path ON managed_audio(relative_path COLLATE NOCASE)
    WHERE relative_path IS NOT NULL;
