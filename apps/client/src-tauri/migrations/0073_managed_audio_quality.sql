-- Measured when a managed file is saved; older files need no migration scan.
ALTER TABLE managed_audio ADD COLUMN audio_quality TEXT
    CHECK (audio_quality IS NULL OR (length(audio_quality) <= 350 AND json_valid(audio_quality)));
