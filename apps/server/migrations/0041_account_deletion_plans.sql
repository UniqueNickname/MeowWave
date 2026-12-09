-- Deletion plans are scoped to one administrator/device/request/target.
-- A new migration preserves the checksum of already-applied migration 0040.
CREATE TABLE account_deletion_plans (
    actor_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    target_id TEXT NOT NULL REFERENCES users(id),
    target_version INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    validated_at INTEGER,
    counts TEXT NOT NULL CHECK (json_valid(counts) AND json_type(counts) = 'object'),
    PRIMARY KEY (actor_id, device_id, request_id),
    FOREIGN KEY (actor_id, device_id) REFERENCES devices(user_id, id)
) STRICT;

CREATE INDEX account_deletion_plans_target ON account_deletion_plans(target_id);
CREATE INDEX account_deletion_plans_expiry ON account_deletion_plans(expires_at);

-- No credentials, account names, device IDs or authentication hashes remain.
-- The domain-separated fingerprints are solely for ACCOUNT_DELETED detection.
CREATE TABLE deleted_account_credentials (
    fingerprint BLOB PRIMARY KEY NOT NULL CHECK (length(fingerprint) = 32),
    user_id TEXT NOT NULL REFERENCES user_deletions(user_id)
) STRICT;

CREATE INDEX deleted_account_credentials_user ON deleted_account_credentials(user_id);
