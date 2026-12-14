-- Durable reservation before the first external request; not a retry queue.
CREATE TABLE recommendation_catalog_daily (
    slot TEXT PRIMARY KEY NOT NULL,
    started_at INTEGER NOT NULL,
    finished_at INTEGER
) STRICT;
