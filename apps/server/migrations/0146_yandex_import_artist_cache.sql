-- Durable, account- and job-scoped metadata-only artist analysis.
CREATE TABLE yandex_import_artist_cache (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    job_id TEXT NOT NULL,
    artist_key TEXT NOT NULL,
    policy TEXT NOT NULL,
    payload TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, job_id, artist_key)
) STRICT;
CREATE INDEX yandex_import_artist_cache_age ON yandex_import_artist_cache(updated_at);
