-- Previously resolved names were imported under a separate artist identity
-- without a link back to the original local seed. Retry their discovery now.
DELETE FROM recommendation_artist_relation_refresh
WHERE NOT EXISTS (
    SELECT 1 FROM discovery_artist_identities d
    WHERE d.artist_id = recommendation_artist_relation_refresh.artist_id
);
