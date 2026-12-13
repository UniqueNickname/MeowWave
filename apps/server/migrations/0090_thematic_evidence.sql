-- Only future snapshots use the new coverage and explicit evidence rules.
UPDATE recommendation_templates SET min_candidates = 15, version = '3'
WHERE id IN ('decade_2010s','decade_2020s','rock','metal','electronic','hip_hop','game_music','anime');

INSERT INTO recommendation_templates (id, version, title_key, predicate, size, min_candidates) VALUES
    ('japanese_rock', '1', 'thematic.japanese_rock', '{"tags_any":["j-rock","japanese rock"],"preferred_tags":["japanese"]}', 40, 15),
    ('alternative_metal', '1', 'thematic.alternative_metal', '{"tags_any":["alternative metal"],"preferred_tags":["nu metal"]}', 40, 15),
    ('industrial_metal', '1', 'thematic.industrial_metal', '{"tags_any":["industrial metal"]}', 40, 15),
    ('heavy', '1', 'thematic.heavy', '{"tags_any":["heavy metal","death metal","metalcore","hardcore punk","thrash metal"]}', 40, 15),
    ('rock_2000s', '1', 'thematic.rock_2000s', '{"decade":2000,"tags_any":["rock","alternative rock","hard rock","indie rock"]}', 40, 15),
    ('rock_2010s', '1', 'thematic.rock_2010s', '{"decade":2010,"tags_any":["rock","alternative rock","hard rock","indie rock"]}', 40, 15),
    ('synthwave', '1', 'thematic.synthwave', '{"tags_any":["synthwave","outrun","retrowave"]}', 40, 15),
    ('darkwave', '1', 'thematic.darkwave', '{"tags_any":["darkwave","dark wave"]}', 40, 15),
    ('night_drive', '1', 'thematic.night_drive', '{"recording_tags_any":["night drive","night driving"]}', 40, 15),
    ('workout', '1', 'thematic.workout', '{"recording_tags_any":["workout","exercise music","training music"]}', 40, 15),
    ('energetic', '1', 'thematic.energetic', '{"recording_tags_any":["energetic","high energy"]}', 40, 15),
    ('calm', '1', 'thematic.calm', '{"recording_tags_any":["calm","relaxing","peaceful"]}', 40, 15),
    ('atmospheric', '1', 'thematic.atmospheric', '{"recording_tags_any":["atmospheric","ethereal"]}', 40, 15),
    ('instrumental', '1', 'thematic.instrumental', '{"recording_tags_any":["instrumental"]}', 40, 15),
    ('female_vocal', '1', 'thematic.female_vocal', '{"recording_tags_any":["female vocals","female vocal"]}', 40, 15);
