DROP INDEX outbox_active_playlist_removal_idx;
CREATE UNIQUE INDEX outbox_active_playlist_removal_idx ON outbox (
    entity_id, json_extract(payload, '$.item_id')
) WHERE kind = 'playlist_item' AND state IN ('pending', 'acknowledged', 'conflict') AND json_extract(payload, '$.action') = 'remove';

DROP VIEW pending_playlist_removals;
CREATE VIEW pending_playlist_removals AS
SELECT entity_id AS playlist_id, json_extract(payload, '$.item_id') AS item_id
FROM outbox
WHERE kind = 'playlist_item' AND state IN ('pending', 'acknowledged', 'conflict') AND json_extract(payload, '$.action') = 'remove';
