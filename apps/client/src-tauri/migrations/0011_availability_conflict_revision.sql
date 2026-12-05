ALTER TABLE outbox ADD COLUMN conflict_revision INTEGER CHECK (conflict_revision >= 0);

UPDATE outbox
SET conflict_revision = (
    SELECT version FROM cached_entities WHERE kind = 'availability'
      AND entity_id = outbox.entity_id AND version <> outbox.base_version
)
WHERE kind = 'availability' AND state = 'conflict';
