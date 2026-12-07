CREATE TABLE import_previews (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id),
    source TEXT NOT NULL CHECK (source IN (
        'm3u', 'm3u8', 'csv', 'json', 'txt', 'spotify', 'yandex', 'local_files', 'manual'
    )),
    checksum TEXT NOT NULL CHECK (length(checksum) = 64),
    state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'applied', 'expired')),
    counts TEXT NOT NULL CHECK (json_valid(counts)),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    applied_at INTEGER,
    playlist_id TEXT REFERENCES playlists (id),
    result TEXT CHECK (json_valid(result)),
    UNIQUE (user_id, id)
) STRICT;
CREATE INDEX import_previews_owner_idx ON import_previews (user_id, created_at DESC, id);
CREATE INDEX import_previews_checksum_idx ON import_previews (user_id, source, checksum, state);

CREATE TABLE import_preview_items (
    preview_id TEXT NOT NULL REFERENCES import_previews (id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    line_id TEXT NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload)),
    state TEXT NOT NULL CHECK (state IN ('exact', 'probable', 'unmatched', 'duplicate', 'unavailable')),
    recording_id TEXT REFERENCES recordings (id),
    provider_ref TEXT,
    already_imported INTEGER NOT NULL DEFAULT 0 CHECK (already_imported IN (0, 1)),
    duplicate_of INTEGER,
    candidates TEXT NOT NULL CHECK (json_valid(candidates)),
    PRIMARY KEY (preview_id, position),
    UNIQUE (preview_id, line_id)
) STRICT;

CREATE TABLE import_links (
    user_id TEXT NOT NULL REFERENCES users (id),
    source TEXT NOT NULL,
    provider_ref TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    first_preview_id TEXT NOT NULL REFERENCES import_previews (id) ON DELETE CASCADE,
    last_preview_id TEXT NOT NULL REFERENCES import_previews (id) ON DELETE CASCADE,
    first_seen_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, source, provider_ref)
) STRICT;
CREATE INDEX import_links_recording_idx ON import_links (recording_id);

CREATE TABLE import_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    preview_id TEXT NOT NULL REFERENCES import_previews (id) ON DELETE CASCADE,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id),
    FOREIGN KEY (user_id, preview_id) REFERENCES import_previews (user_id, id)
) STRICT;
