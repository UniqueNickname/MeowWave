-- Monochrome sessions solved by client Turnstile overlays, shared with
-- Storage through Server. Any account may push; Storage reads the newest
-- unexpired row, so a fresher challenge always replaces an older one.
CREATE TABLE storage_monochrome_sessions (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users (id),
    session TEXT NOT NULL CHECK (length(session) BETWEEN 1 AND 512),
    expires_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;