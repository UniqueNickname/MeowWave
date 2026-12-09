CREATE TABLE auto_download_intents (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    next_attempt_at INTEGER NOT NULL DEFAULT 0,
    suppressed INTEGER NOT NULL DEFAULT 0 CHECK (suppressed IN (0, 1)),
    PRIMARY KEY (device_id, recording_id)
) STRICT;
CREATE TABLE auto_download_policy (
    device_id TEXT PRIMARY KEY NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    max_managed_bytes INTEGER NOT NULL DEFAULT 5368709120 CHECK (max_managed_bytes >= 0),
    reserve_free_bytes INTEGER NOT NULL DEFAULT 268435456 CHECK (reserve_free_bytes >= 0)
) STRICT;
CREATE VIEW auto_download_likes AS
WITH RECURSIVE linked(source, id, active, changed_at, local_seq) AS (
    SELECT entity_id, entity_id, json_extract(payload, '$.active'),
           unixepoch(json_extract(payload, '$.changed_at'), 'subsec'), 0
    FROM cached_entities WHERE kind = 'like'
    UNION
    SELECT entity_id, entity_id, active, NULL, local_seq FROM pending_likes
    UNION
    SELECT linked.source, json_extract(redirect.payload, '$.recording_id'),
           linked.active, linked.changed_at, linked.local_seq
    FROM linked JOIN cached_entities redirect ON redirect.kind = 'recording_redirect'
         AND redirect.entity_id = linked.id
), ranked AS (
    SELECT id, active, row_number() OVER (PARTITION BY id
        ORDER BY local_seq DESC, changed_at DESC, (source = id) DESC, source DESC) AS priority
    FROM linked
)
SELECT DISTINCT ranked.id AS recording_id
FROM ranked
JOIN cached_entities recording ON recording.kind = 'recording' AND recording.entity_id = ranked.id
WHERE ranked.priority = 1 AND ranked.active = 1
AND EXISTS (SELECT 1 FROM sync_state WHERE scope = 'library' AND include_likes = 1)
AND NOT EXISTS (SELECT 1 FROM cached_entities WHERE kind = 'recording_redirect' AND entity_id = ranked.id)
AND NOT EXISTS (
    SELECT 1 FROM linked JOIN outbox ON outbox.entity_id = linked.source
    WHERE linked.id = ranked.id AND outbox.kind = 'like' AND outbox.state = 'conflict'
);
