-- Existing clients derived a device UUID from the normalized login.
-- Keep the pre-rename seed for recognizing those devices after a login change.
CREATE TABLE user_device_name_seeds (
    user_id TEXT PRIMARY KEY NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    username_key TEXT NOT NULL
) STRICT;
