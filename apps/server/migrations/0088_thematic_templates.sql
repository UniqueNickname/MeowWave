-- Preserve published snapshots; update the defaults only for future runs.
UPDATE recommendation_templates SET size = 40, version = '2'
WHERE id IN ('decade_2010s', 'decade_2020s');

INSERT INTO recommendation_templates (id, version, title_key, predicate, size, min_candidates) VALUES
    ('rock', '1', 'thematic.rock', '{"tags_any":["rock","alternative rock","hard rock","indie rock"]}', 40, 10),
    ('metal', '1', 'thematic.metal', '{"tags_any":["metal","alternative metal","heavy metal","industrial metal","metalcore"]}', 40, 10),
    ('electronic', '1', 'thematic.electronic', '{"tags_any":["electronic","electronica","techno","house","drum and bass","synthwave"]}', 40, 10),
    ('hip_hop', '1', 'thematic.hip_hop', '{"tags_any":["hip hop","hip-hop","rap","trap"]}', 40, 10),
    ('game_music', '1', 'thematic.game_music', '{"tags_any":["video game music","video game soundtrack","game soundtrack","vgm"]}', 40, 10),
    ('anime', '1', 'thematic.anime', '{"tags_any":["anime","anime soundtrack","anisong"]}', 40, 10);
