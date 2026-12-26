, phases AS (
    SELECT s.id, CASE
        WHEN EXISTS (SELECT 1 FROM embeddings e
            WHERE e.recording_id=s.id AND e.model_id=?2 AND e.version=?3 AND e.dim=?4)
            THEN 'ready'
        WHEN j.status='running' AND j.lease_until>?5 THEN 'running'
        WHEN j.status IN ('queued','running') THEN 'queued'
        WHEN j.status='retry' THEN 'retry'
        WHEN j.status='failed' THEN 'failed'
        ELSE 'not_queued' END AS phase
    FROM scoped s
    LEFT JOIN jobs j ON j.kind='embedding_analysis' AND j.scope=s.id AND j.slot=?6
)
