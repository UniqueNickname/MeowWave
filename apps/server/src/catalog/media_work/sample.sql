, sample AS (
    SELECT id,phase,COUNT(*) OVER() AS total,
        SUM(phase='ready') OVER() AS complete,
        SUM(phase='running') OVER() AS active,
        SUM(phase IN ('queued','pending')) OVER() AS pending,
        SUM(phase IN ('retry','failed')) OVER() AS failed,
        SUM(phase='missing') OVER() AS missing,
        SUM(phase='not_queued') OVER() AS not_queued
    FROM phases
    ORDER BY CASE phase WHEN 'running' THEN 0 WHEN 'pending' THEN 1 WHEN 'queued' THEN 1
        WHEN 'retry' THEN 2 WHEN 'failed' THEN 2 WHEN 'ready' THEN 3
        WHEN 'missing' THEN 4 ELSE 5 END, id
    LIMIT 40
)
SELECT s.id AS recording_id,substr(r.title,1,160) AS title,
    substr((SELECT group_concat(name, ', ') FROM (
        SELECT a.name FROM recording_credits c JOIN artists a ON a.id=c.artist_id
        WHERE c.recording_id=r.id ORDER BY c.position
    )),1,160) AS artist,
    substr((SELECT rel.title FROM release_tracks rt JOIN releases rel ON rel.id=rt.release_id
        WHERE rt.recording_id=r.id ORDER BY rel.id LIMIT 1),1,160) AS album,
    r.duration_ms,s.phase,s.total,s.complete,s.active,s.pending,s.failed,s.missing,s.not_queued
FROM sample s JOIN recordings r ON r.id=s.id
ORDER BY CASE s.phase WHEN 'running' THEN 0 WHEN 'pending' THEN 1 WHEN 'queued' THEN 1
    WHEN 'retry' THEN 2 WHEN 'failed' THEN 2 WHEN 'ready' THEN 3
    WHEN 'missing' THEN 4 ELSE 5 END, s.id
