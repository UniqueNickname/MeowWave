-- Existing assets retain their original M4A paths; never rewrite applied migrations.
ALTER TABLE managed_audio ADD COLUMN extension TEXT NOT NULL DEFAULT 'm4a'
    CHECK (extension IN ('m4a', 'mp3', 'flac', 'wav'));
