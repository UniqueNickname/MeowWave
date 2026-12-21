-- The track menu checks exact, authoritative discovery identifiers only.
CREATE INDEX recording_feedback_discovery_evidence ON metadata_evidence(
    origin, json_extract(value, '$.discovery_id'), entity_id
)
WHERE kind='recording' AND field='metadata';
