CREATE TABLE preference_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
