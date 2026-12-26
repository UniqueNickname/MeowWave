, lyric_states AS (
    -- Only current, verified, permitted audio candidates count. A stale
    -- generation/query, deleted copy or unavailable node cannot imply a ready text.
    SELECT c.recording_id, min(CASE l.status
        WHEN 'ready' THEN 0
        WHEN 'retry' THEN 2
        WHEN 'missing' THEN 3
        ELSE 1
        END) AS state
    FROM scoped s JOIN storage_lyrics_candidates c ON c.recording_id=s.id
    JOIN storage_nodes n ON n.id=c.node_id AND n.forgotten=0
    LEFT JOIN storage_lyrics l ON l.node_id=c.node_id AND l.asset_id=c.asset_id
        AND l.generation=c.generation AND l.query=c.query
    WHERE c.last_heartbeat>?2 AND length(c.query)<=4096
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d
          WHERE d.node_id=c.node_id AND d.object_key=c.audio_digest AND d.completed_at IS NULL)
    GROUP BY c.recording_id
), phases AS (
    SELECT s.id, CASE v.state
        WHEN 0 THEN 'ready'
        WHEN 1 THEN 'pending'
        WHEN 2 THEN 'retry'
        WHEN 3 THEN 'missing'
        ELSE 'not_queued' END AS phase
    FROM scoped s LEFT JOIN lyric_states v ON v.recording_id=s.id
)
