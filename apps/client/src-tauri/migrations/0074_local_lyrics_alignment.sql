-- Device-local derived timing only; never stored in the provider cache or sync outbox.
CREATE TABLE local_lyrics_alignment (
    id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL,
    query TEXT NOT NULL CHECK (length(query) <= 4096),
    title TEXT NOT NULL,
    source_hash TEXT NOT NULL CHECK (length(source_hash) = 64),
    audio_hash TEXT NOT NULL CHECK (length(audio_hash) = 64),
    state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'paused', 'ready', 'failed', 'cancelled')),
    error TEXT,
    worker TEXT,
    claim_token TEXT,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 3),
    result TEXT CHECK (length(result) <= 262144),
    coverage REAL CHECK (coverage BETWEEN 0 AND 1),
    confidence REAL CHECK (confidence BETWEEN 0 AND 1),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    UNIQUE (recording_id, query, source_hash, audio_hash),
    CHECK ((state = 'running') = (worker IS NOT NULL AND claim_token IS NOT NULL)),
    CHECK ((state = 'ready') = (result IS NOT NULL AND coverage IS NOT NULL AND confidence IS NOT NULL)),
    CHECK ((state = 'failed') = (error IS NOT NULL))
) STRICT;
CREATE INDEX local_lyrics_alignment_fifo ON local_lyrics_alignment(state, created_at);
CREATE UNIQUE INDEX local_lyrics_alignment_one_running ON local_lyrics_alignment(state) WHERE state = 'running';
