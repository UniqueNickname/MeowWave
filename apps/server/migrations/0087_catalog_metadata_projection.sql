-- Provider-verified descriptive credits are displayable; title-only
-- recommendation guesses remain isolated and never authorize audio matching.
CREATE VIEW catalog_display_credits AS
SELECT recording_id, position, artist_id, role FROM recording_credits
UNION ALL
SELECT h.recording_id, 1, h.artist_id, 'credited'
FROM recommendation_recording_hints h
WHERE NOT EXISTS (
    SELECT 1 FROM recording_credits c WHERE c.recording_id=h.recording_id AND c.role='credited'
);

CREATE INDEX IF NOT EXISTS metadata_evidence_recording_lookup
ON metadata_evidence(entity_id, kind, field, origin, observed_at DESC, id DESC);

CREATE VIEW catalog_track_metadata AS
SELECT r.id AS recording_id,
       json_object(
           'revision', r.revision,
           'status', CASE
               WHEN EXISTS(SELECT 1 FROM recording_credits c WHERE c.recording_id=r.id AND c.role='credited') THEN 'catalog'
               WHEN EXISTS(SELECT 1 FROM recommendation_recording_hints h WHERE h.recording_id=r.id) THEN 'provider'
               ELSE 'incomplete' END,
           'album_title', coalesce(p.title, json_extract(e.value,'$.album_title'), da_title.title),
           'release_id', coalesce(p.id, da.release_id),
           'discovery_album_id', CASE WHEN p.id IS NULL THEN json_extract(e.value,'$.album_id') ELSE pd.discovery_id END,
           'discovery_id', json_extract(e.value,'$.discovery_id'),
           'artwork_url', CASE WHEN p.id IS NULL THEN coalesce(json_extract(e.value,'$.artwork_url'), da.artwork)
                               ELSE pd.artwork END
       ) AS metadata
FROM recordings r
LEFT JOIN metadata_evidence e ON e.id=(
    SELECT ev.id FROM metadata_evidence ev
    WHERE ev.entity_id=r.id AND ev.kind='recording' AND ev.field='metadata' AND ev.origin='deezer'
    ORDER BY ev.observed_at DESC,ev.id DESC LIMIT 1
)
LEFT JOIN releases p ON p.id=(
    SELECT rt.release_id FROM release_tracks rt
    JOIN releases rel ON rel.id=rt.release_id
    JOIN release_groups g ON g.id=rel.group_id
    WHERE rt.recording_id=r.id
    ORDER BY CASE g.type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
             rel.release_date IS NULL, rel.release_date, rel.id LIMIT 1
)
LEFT JOIN discovery_album_identities pd ON pd.release_id=p.id
LEFT JOIN discovery_album_identities da ON da.discovery_id=json_extract(e.value,'$.album_id')
LEFT JOIN releases da_title ON da_title.id=da.release_id;

UPDATE sync_state SET epoch=lower(hex(randomblob(16))) WHERE singleton=1;
