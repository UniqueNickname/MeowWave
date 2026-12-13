-- Preserve insertion order independently of playlist playback order.
CREATE TABLE playlist_item_additions (
    item_id TEXT PRIMARY KEY NOT NULL REFERENCES playlist_items(id) ON DELETE CASCADE,
    added_order INTEGER NOT NULL CHECK(added_order > 0),
    added_at INTEGER
) STRICT;

-- Historical timestamps are not known. Use the existing order once, without
-- claiming that it is the historical date or sequence of additions.
INSERT INTO playlist_item_additions(item_id, added_order, added_at)
SELECT id, row_number() OVER (PARTITION BY playlist_id ORDER BY order_key, id), NULL
FROM playlist_items;

CREATE TRIGGER playlist_item_added AFTER INSERT ON playlist_items
BEGIN
    INSERT INTO playlist_item_additions(item_id, added_order, added_at)
    SELECT NEW.id, coalesce(max(a.added_order), 0) + 1,
           CAST(unixepoch('subsec') * 1000 AS INTEGER)
    FROM playlist_item_additions a JOIN playlist_items i ON i.id = a.item_id
    WHERE i.playlist_id = NEW.playlist_id;
END;
