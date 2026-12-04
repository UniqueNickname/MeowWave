CREATE TABLE operation_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    op_id TEXT NOT NULL,
    local_seq INTEGER NOT NULL CHECK (local_seq > 0),
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    result TEXT NOT NULL CHECK (json_valid(result)),
    succeeded INTEGER NOT NULL CHECK (succeeded IN (0, 1)),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, device_id, op_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
