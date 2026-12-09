CREATE TABLE local_release_pages (
    page_url TEXT PRIMARY KEY NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(payload) <= 524288),
    observed_at INTEGER NOT NULL
) STRICT;
CREATE INDEX local_release_pages_age ON local_release_pages (observed_at);
