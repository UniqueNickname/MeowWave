-- A server-issued session capability, not a platform asserted by the caller.
ALTER TABLE sessions ADD COLUMN desktop_authorized INTEGER NOT NULL DEFAULT 0 CHECK(desktop_authorized IN (0,1));
-- Migration trust anchor: only still-live Windows sessions issued BEFORE
-- mobile support. New password logins never receive this capability from
-- their platform string. A legacy session can enroll a durable device key.
UPDATE sessions SET desktop_authorized=1
WHERE revoked_at IS NULL AND expires_at > unixepoch('now')*1000
  AND EXISTS(SELECT 1 FROM devices d WHERE d.id=sessions.device_id AND d.user_id=sessions.user_id AND d.platform='windows' AND d.revoked_at IS NULL);

CREATE TABLE desktop_device_keys (
    device_id TEXT PRIMARY KEY NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    proof_hash BLOB NOT NULL CHECK(length(proof_hash)=32),
    enrolled_at INTEGER NOT NULL
) STRICT;

CREATE TABLE desktop_enrollments (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    code_hash BLOB NOT NULL UNIQUE CHECK(length(code_hash)=32),
    user_version INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;
