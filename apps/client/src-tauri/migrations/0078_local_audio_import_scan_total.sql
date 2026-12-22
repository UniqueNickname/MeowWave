-- Existing jobs did not record the full scan size. Keep it unknown for them;
-- new jobs persist the original total even after the scanner is released.
ALTER TABLE local_audio_import_jobs ADD COLUMN scan_total INTEGER
    CHECK (scan_total IS NULL OR scan_total BETWEEN 1 AND 25000);
