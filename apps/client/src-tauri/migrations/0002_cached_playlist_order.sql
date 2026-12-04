CREATE INDEX cached_playlist_order_idx ON cached_entities (
    json_extract(payload, '$.playlist_id'),
    json_extract(payload, '$.position'),
    entity_id
) WHERE kind = 'playlist_item';
