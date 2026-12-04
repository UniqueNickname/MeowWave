CREATE TABLE refresh_receipts (
    token_hash BLOB PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id),
    request_id TEXT NOT NULL,
    user_version INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    retry_until INTEGER NOT NULL,
    sealed_response BLOB,
    UNIQUE (session_id, request_id)
) STRICT;

CREATE INDEX refresh_receipts_expiry ON refresh_receipts(expires_at);
CREATE INDEX refresh_receipts_retry ON refresh_receipts(retry_until) WHERE sealed_response IS NOT NULL;
