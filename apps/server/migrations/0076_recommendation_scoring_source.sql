ALTER TABLE recommendation_run_items ADD COLUMN scoring_source TEXT
    CHECK (scoring_source IS NULL OR (json_valid(scoring_source) AND json_type(scoring_source) = 'object'));
