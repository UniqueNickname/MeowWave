DELETE FROM recommendation_track_refresh
WHERE NOT EXISTS (
    SELECT 1 FROM recommendation_track_relations
    WHERE seed_id = recommendation_track_refresh.recording_id
);
