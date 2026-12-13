DROP VIEW local_playlist_creations;

CREATE VIEW local_playlist_creations AS
SELECT entity_id, op_id,
       CASE WHEN state = 'conflict' THEN 'conflict' ELSE 'pending' END AS creation_status,
       json_object('id', entity_id, 'title', json_extract(payload, '$.title'),
                   'description', json_extract(payload, '$.description'),
                   'revision', 1) AS payload
FROM outbox WHERE kind = 'playlist_create';
