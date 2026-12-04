CREATE TABLE users (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL,
    username_key TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL CHECK (role IN ('user', 'admin')),
    status TEXT NOT NULL CHECK (status IN ('active', 'blocked', 'must_change_password')),
    version INTEGER NOT NULL CHECK (version >= 1),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE devices (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users(id),
    name TEXT NOT NULL,
    platform TEXT NOT NULL CHECK (platform IN ('windows', 'android')),
    last_seen INTEGER NOT NULL,
    revoked_at INTEGER,
    UNIQUE (user_id, id)
) STRICT;

CREATE TABLE sessions (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    access_hash BLOB NOT NULL UNIQUE,
    refresh_hash BLOB NOT NULL UNIQUE,
    previous_refresh_hash BLOB UNIQUE,
    expires_at INTEGER NOT NULL,
    access_expires_at INTEGER NOT NULL,
    revoked_at INTEGER,
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id, id)
) STRICT;

CREATE INDEX sessions_device ON sessions(user_id, device_id);
CREATE INDEX sessions_expiry ON sessions(expires_at);

CREATE TABLE invites (
    id TEXT PRIMARY KEY NOT NULL,
    token_hash BLOB NOT NULL UNIQUE,
    created_by TEXT NOT NULL REFERENCES users(id),
    expires_at INTEGER NOT NULL,
    used_by TEXT REFERENCES users(id),
    revoked_at INTEGER,
    used_at INTEGER,
    CHECK ((used_by IS NULL) = (used_at IS NULL))
) STRICT;

CREATE INDEX invites_creator ON invites(created_by);
CREATE INDEX invites_consumer ON invites(used_by);
CREATE INDEX invites_expiry ON invites(expires_at);

CREATE TABLE preferences (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id),
    data TEXT NOT NULL CHECK (json_valid(data) AND json_type(data) = 'object'),
    privacy TEXT NOT NULL CHECK (json_valid(privacy) AND json_type(privacy) = 'object'),
    version INTEGER NOT NULL CHECK (version >= 1)
) STRICT;
