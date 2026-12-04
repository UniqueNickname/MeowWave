ALTER TABLE invites ADD COLUMN label TEXT;

CREATE TABLE invite_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    invite_id TEXT NOT NULL REFERENCES invites(id),
    digest BLOB NOT NULL,
    retry_until INTEGER NOT NULL,
    sealed_response BLOB,
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id, id)
) STRICT;

CREATE INDEX invite_receipts_invite ON invite_receipts(invite_id);
CREATE INDEX invite_receipts_retry ON invite_receipts(retry_until) WHERE sealed_response IS NOT NULL;
