-- Stable IDs and archived snapshots are unchanged.
UPDATE recommendation_templates
SET version = '2', predicate = json_set(
    predicate, '$.measurement',
    CASE id WHEN 'energetic' THEN 'energy_high'
            WHEN 'calm' THEN 'energy_low'
            WHEN 'instrumental' THEN 'instrumental' END
)
WHERE id IN ('energetic', 'calm', 'instrumental');
