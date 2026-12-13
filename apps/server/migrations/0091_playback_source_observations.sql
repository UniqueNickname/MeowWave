-- Playback is evidence of a usable provider identity, not a local audio
-- asset, a shared-storage intent, or permission to retain audio.
CREATE TABLE playback_source_observations (
    source_id TEXT PRIMARY KEY NOT NULL REFERENCES recording_sources(id) ON DELETE CASCADE,
    observed_at INTEGER NOT NULL
) STRICT;
