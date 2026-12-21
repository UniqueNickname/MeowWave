-- Cached exact server proof, independent of display titles and audio providers.
CREATE TABLE verified_discovery_recording_pairs (
    monochrome_track TEXT PRIMARY KEY NOT NULL,
    deezer_track TEXT NOT NULL UNIQUE
) STRICT;

CREATE VIEW verified_discovery_recording_aliases AS
    SELECT monochrome_track AS discovery_id, deezer_track AS alias_id
    FROM verified_discovery_recording_pairs
    UNION ALL
    SELECT deezer_track AS discovery_id, monochrome_track AS alias_id
    FROM verified_discovery_recording_pairs;

CREATE TRIGGER inventory_verified_recording_alias_insert
AFTER INSERT ON verified_discovery_recording_pairs
BEGIN
    UPDATE download_inventory_stamp SET token=lower(hex(randomblob(16))) WHERE singleton=1;
END;
