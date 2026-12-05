ALTER TABLE outbox ADD COLUMN confirmed_entity_id TEXT;

CREATE INDEX outbox_likes_by_entity_idx ON outbox (entity_id, state, local_seq) WHERE kind = 'like';

CREATE VIEW pending_likes AS
SELECT entity_id, local_seq, json_extract(payload, '$.active') AS active
FROM outbox p
WHERE kind = 'like' AND state IN ('pending', 'acknowledged')
  AND NOT EXISTS (
    SELECT 1 FROM outbox c WHERE c.kind = 'like' AND c.entity_id = p.entity_id AND c.state = 'conflict'
  );
