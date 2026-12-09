-- Owner-approved removal of one physical copy; catalogue metadata survives.
CREATE TABLE storage_deletions (
    id TEXT PRIMARY KEY NOT NULL,
    node_id TEXT NOT NULL,
    object_key TEXT NOT NULL,
    requested_at INTEGER NOT NULL,
    completed_at INTEGER,
    FOREIGN KEY (node_id, object_key) REFERENCES storage_objects(node_id, object_key)
) STRICT;
CREATE UNIQUE INDEX storage_deletions_pending ON storage_deletions(node_id, object_key)
    WHERE completed_at IS NULL;
