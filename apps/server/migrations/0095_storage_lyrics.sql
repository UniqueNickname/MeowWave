-- Shared lyrics metadata only; text bytes remain on the Storage node.
CREATE TABLE storage_lyrics (
    node_id TEXT NOT NULL,
    asset_id TEXT NOT NULL,
    generation INTEGER NOT NULL CHECK (generation > 0),
    query TEXT NOT NULL CHECK (json_valid(query)),
    status TEXT NOT NULL CHECK (status IN ('ready','missing','retry')),
    digest TEXT CHECK (digest IS NULL OR (length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*')),
    size_bytes INTEGER CHECK (size_bytes BETWEEN 1 AND 2097152),
    format TEXT CHECK (format IN ('plain','lrc')),
    next_attempt_at INTEGER NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures BETWEEN 0 AND 16),
    PRIMARY KEY (node_id, asset_id),
    FOREIGN KEY (asset_id, node_id) REFERENCES storage_audio_objects(asset_id, node_id) ON DELETE CASCADE,
    CHECK ((status='ready' AND digest IS NOT NULL AND size_bytes IS NOT NULL AND format IS NOT NULL)
        OR (status<>'ready' AND digest IS NULL AND size_bytes IS NULL AND format IS NULL))
) STRICT;

CREATE INDEX storage_lyrics_due ON storage_lyrics(node_id, next_attempt_at);

-- Recompute the exact query from the current canonical catalogue. Changed
-- metadata invalidates a prior match, including artist credits and duration.
CREATE VIEW storage_lyrics_candidates AS
WITH RECURSIVE linked(asset_id, recording_id) AS (
    SELECT id, recording_id FROM audio_assets
    UNION
    SELECT l.asset_id, r.merged_to FROM linked l JOIN recordings r ON r.id=l.recording_id
    WHERE r.merged_to IS NOT NULL
)
SELECT x.node_id, n.generation, n.endpoint, n.last_heartbeat,
       a.id AS asset_id, r.id AS recording_id, o.object_key AS audio_digest,
       json_object(
           'title',r.title,
           'artist',coalesce((SELECT group_concat(name, ', ') FROM (
               SELECT ar.name FROM recording_credits c JOIN artists ar ON ar.id=c.artist_id
               WHERE c.recording_id=r.id ORDER BY c.position
           )), ''),
           'album',(SELECT rel.title FROM release_tracks rt JOIN releases rel ON rel.id=rt.release_id
               WHERE rt.recording_id=r.id ORDER BY rel.id LIMIT 1),
           'duration_ms',coalesce(r.duration_ms,a.duration_ms),
           'external_id',NULL,
           'version_kind',r.version_kind
       ) AS query
FROM storage_audio_objects x
JOIN audio_assets a ON a.id=x.asset_id
JOIN linked l ON l.asset_id=a.id
JOIN recordings r ON r.id=l.recording_id AND r.merged_to IS NULL
JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
JOIN storage_nodes n ON n.id=x.node_id
WHERE a.verification_state='verified' AND a.sha256=o.object_key AND a.size_bytes=o.size_bytes
  AND o.status='ready' AND o.generation=n.generation
  AND n.enabled=1 AND n.revoked_at IS NULL
  AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id=a.id AND p.kind='audio')
  AND EXISTS (SELECT 1 FROM recording_credits c WHERE c.recording_id=r.id);
