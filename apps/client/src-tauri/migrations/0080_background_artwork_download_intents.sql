-- Only new managed-audio commits create an intent; existing files are not
-- backfilled into the generation queue.
CREATE TABLE background_artwork_download_intents (
    recording_id TEXT PRIMARY KEY REFERENCES managed_audio(recording_id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL,
    next_attempt INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX background_artwork_download_intents_due ON background_artwork_download_intents(next_attempt, recording_id);
