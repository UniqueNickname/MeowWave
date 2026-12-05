CREATE TABLE playback_attempts (
    device_id TEXT NOT NULL,
    attempt_id TEXT NOT NULL,
    user_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    first_seq INTEGER NOT NULL CHECK (first_seq > 0),
    started_at INTEGER NOT NULL,
    ended_at INTEGER,
    listened_ms INTEGER NOT NULL CHECK (listened_ms >= 0),
    duration_seq INTEGER,
    duration_ms INTEGER CHECK (duration_ms > 0),
    unique_ms INTEGER NOT NULL CHECK (unique_ms >= 0),
    union_ranges TEXT NOT NULL CHECK (json_valid(union_ranges) AND json_type(union_ranges) = 'array'),
    context TEXT NOT NULL CHECK (json_valid(context) AND json_type(context) = 'object'),
    terminal TEXT CHECK (terminal IN ('skip', 'finish', 'interrupted', 'error')),
    replay_of TEXT,
    coverage REAL GENERATED ALWAYS AS (unique_ms * 1.0 / duration_ms) VIRTUAL,
    qualified INTEGER GENERATED ALWAYS AS (
        listened_ms >= min(45000, coalesce(duration_ms / 2.0, 45000))
    ) VIRTUAL,
    quick_skip INTEGER GENERATED ALWAYS AS (
        terminal IS 'skip' AND listened_ms < min(15000, coalesce(duration_ms / 5.0, 15000))
    ) VIRTUAL,
    full INTEGER GENERATED ALWAYS AS (
        coalesce(coverage >= 0.8 AND terminal IS NOT 'error', 0)
    ) VIRTUAL,
    PRIMARY KEY (device_id, attempt_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

CREATE INDEX playback_attempts_owner_started ON playback_attempts (user_id, started_at);
