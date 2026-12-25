-- Keep measured audio-stream bitrate separately from legacy container estimates.
-- Only verified publication by the owning Storage writes this evidence.
CREATE TABLE storage_audio_stream_measurements (
    asset_id TEXT PRIMARY KEY NOT NULL REFERENCES audio_assets(id) ON DELETE CASCADE,
    bitrate INTEGER NOT NULL CHECK (bitrate BETWEEN 1 AND 20000000)
) STRICT;
