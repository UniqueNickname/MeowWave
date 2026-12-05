CREATE INDEX cached_availability_recording_idx
    ON cached_entities (json_extract(payload, '$.recording_id'))
    WHERE kind = 'availability';
