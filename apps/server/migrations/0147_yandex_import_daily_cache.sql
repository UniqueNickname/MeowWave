-- Preserve existing job checkpoints while making artist analysis reusable across jobs.
ALTER TABLE yandex_import_artist_cache RENAME TO yandex_import_artist_cache_legacy;

CREATE TABLE yandex_import_artist_cache (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    policy TEXT NOT NULL,
    artist_key TEXT NOT NULL,
    aliases TEXT NOT NULL,
    payload TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    completed_at INTEGER,
    PRIMARY KEY (user_id, policy, artist_key)
) STRICT;

WITH checkpoints AS (
    SELECT *,CASE WHEN json_extract(payload,'$.next_group') >= json_array_length(payload,'$.groups')
                    AND json_extract(payload,'$.next_album') >= json_array_length(payload,'$.albums')
                  THEN updated_at END AS completed_at
    FROM yandex_import_artist_cache_legacy WHERE json_valid(payload)
), ranked AS (
    SELECT *,row_number() OVER (
        PARTITION BY user_id,policy,artist_key
        ORDER BY (completed_at IS NOT NULL AND completed_at > CAST(unixepoch() AS INTEGER)*1000-86400000) DESC,
                 updated_at DESC,job_id
    ) AS newest
    FROM checkpoints
)
INSERT INTO yandex_import_artist_cache
    (user_id,policy,artist_key,aliases,payload,updated_at,completed_at)
SELECT user_id,policy,artist_key,json_extract(payload,'$.aliases'),payload,updated_at,completed_at
FROM ranked WHERE newest=1;

DROP TABLE yandex_import_artist_cache_legacy;
CREATE INDEX yandex_import_artist_cache_age ON yandex_import_artist_cache(updated_at);
