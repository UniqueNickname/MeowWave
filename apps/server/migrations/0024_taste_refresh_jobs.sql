CREATE TABLE jobs (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL,
    scope TEXT NOT NULL,
    slot TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('queued', 'running', 'retry', 'succeeded', 'failed', 'superseded')),
    scheduled_at INTEGER NOT NULL,
    last_started_at INTEGER,
    succeeded_at INTEGER,
    attempt INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    next_attempt_at INTEGER NOT NULL,
    lease_until INTEGER,
    fence INTEGER NOT NULL DEFAULT 0 CHECK (fence >= 0),
    error_code TEXT,
    details TEXT CHECK (json_valid(details)),
    UNIQUE (kind, scope, slot)
) STRICT;

CREATE INDEX jobs_ready ON jobs (kind, status, next_attempt_at);
