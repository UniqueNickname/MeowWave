-- Поиск по изданиям релизов: таблица документов получает kind 'release'.
-- SQLite не даёт удалять объекты, на которые ссылаются представления и
-- триггеры, поэтому подсистема переиндексации пересобирается целиком:
-- триггеры и вьюхи снимаются, таблица пересоздаётся, затем всё
-- восстанавливается в расширенном виде (релизы, группы релизов, треки).
DROP TRIGGER catalog_recording_insert;
DROP TRIGGER catalog_recording_update;
DROP TRIGGER catalog_recording_delete;
DROP TRIGGER catalog_artist_insert;
DROP TRIGGER catalog_artist_update;
DROP TRIGGER catalog_artist_delete;
DROP TRIGGER catalog_credit_insert;
DROP TRIGGER catalog_credit_update;
DROP TRIGGER catalog_credit_delete;
DROP TRIGGER catalog_alias_insert;
DROP TRIGGER catalog_alias_update;
DROP TRIGGER catalog_alias_delete;
DROP VIEW catalog_reindex;
DROP VIEW catalog_search_forms;
DROP VIEW catalog_alias_dependents;

CREATE TABLE catalog_search_documents_new (
    row_id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('artist', 'recording', 'release')),
    entity_id TEXT NOT NULL,
    UNIQUE (kind, entity_id)
) STRICT;
INSERT INTO catalog_search_documents_new (row_id, kind, entity_id)
    SELECT row_id, kind, entity_id FROM catalog_search_documents;
DROP TABLE catalog_search_documents;
ALTER TABLE catalog_search_documents_new RENAME TO catalog_search_documents;

CREATE VIEW catalog_search_forms AS
SELECT 'artist' AS kind, a.id AS entity_id, a.sort_key AS canonical,
       coalesce((SELECT group_concat(n.search_key, ' ') FROM names n
                 WHERE n.kind = 'artist' AND n.entity_id = a.id), '') AS aliases
FROM artists a
UNION ALL
SELECT 'recording', r.id,
       r.sort_key || ' ' || coalesce((
           SELECT group_concat(a.sort_key, ' ')
           FROM recording_credits c JOIN artists a ON a.id = c.artist_id
           WHERE c.recording_id = r.id
       ), ''),
       coalesce((SELECT group_concat(n.search_key, ' ') FROM names n
                 WHERE n.kind = 'recording' AND n.entity_id = r.id), '') || ' ' ||
       coalesce((SELECT group_concat(n.search_key, ' ') FROM names n
                 JOIN recording_credits c ON c.artist_id = n.entity_id
                 WHERE n.kind = 'artist' AND c.recording_id = r.id), '')
FROM recordings r WHERE r.merged_to IS NULL
UNION ALL
SELECT 'release', rel.id,
       g.sort_key || ' ' || coalesce((
           SELECT group_concat(a.sort_key, ' ')
           FROM (SELECT DISTINCT c.artist_id
                 FROM release_tracks rt JOIN recording_credits c ON c.recording_id = rt.recording_id
                 WHERE rt.release_id = rel.id) x
           JOIN artists a ON a.id = x.artist_id
       ), ''),
       coalesce((SELECT group_concat(n.search_key, ' ') FROM names n
                 WHERE n.kind = 'release' AND n.entity_id = rel.id), '') || ' ' ||
       coalesce((SELECT group_concat(n.search_key, ' ') FROM names n
                 JOIN releases rr ON rr.group_id = n.entity_id
                 WHERE n.kind = 'release_group' AND rr.id = rel.id), '')
FROM releases rel JOIN release_groups g ON g.id = rel.group_id;

CREATE VIEW catalog_alias_dependents AS
SELECT 'artist' AS alias_kind, id AS alias_id, 'artist' AS kind, id AS entity_id FROM artists
UNION ALL SELECT 'artist', artist_id, 'recording', recording_id FROM recording_credits
UNION ALL SELECT 'recording', id, 'recording', id FROM recordings
UNION ALL SELECT 'artist', c.artist_id, 'release', rt.release_id
    FROM release_tracks rt JOIN recording_credits c ON c.recording_id = rt.recording_id
UNION ALL SELECT 'release', id, 'release', id FROM releases
UNION ALL SELECT 'release_group', group_id, 'release', id FROM releases;

CREATE VIEW catalog_reindex AS SELECT kind, entity_id FROM catalog_search_documents;
CREATE TRIGGER catalog_reindex_entity INSTEAD OF INSERT ON catalog_reindex BEGIN
    INSERT INTO catalog_search_documents (kind, entity_id)
        SELECT kind, entity_id FROM catalog_search_forms
        WHERE kind = new.kind AND entity_id = new.entity_id
        ON CONFLICT (kind, entity_id) DO NOTHING;
    DELETE FROM catalog_search_index WHERE rowid = (
        SELECT row_id FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id
    );
    INSERT INTO catalog_search_index (rowid, canonical, aliases)
        SELECT d.row_id, f.canonical, f.aliases FROM catalog_search_forms f
        JOIN catalog_search_documents d ON d.kind = f.kind AND d.entity_id = f.entity_id
        WHERE f.kind = new.kind AND f.entity_id = new.entity_id;
    DELETE FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id
        AND NOT EXISTS (SELECT 1 FROM catalog_search_forms WHERE kind = new.kind AND entity_id = new.entity_id);
END;

CREATE TRIGGER catalog_recording_insert AFTER INSERT ON recordings BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', new.id);
END;
CREATE TRIGGER catalog_recording_update AFTER UPDATE OF sort_key, merged_to ON recordings BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', new.id);
END;
CREATE TRIGGER catalog_recording_delete AFTER DELETE ON recordings BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', old.id);
END;
CREATE TRIGGER catalog_artist_insert AFTER INSERT ON artists BEGIN
    INSERT INTO catalog_reindex VALUES ('artist', new.id);
END;
CREATE TRIGGER catalog_artist_update AFTER UPDATE OF sort_key ON artists BEGIN
    INSERT INTO catalog_reindex
        SELECT DISTINCT kind, entity_id FROM catalog_alias_dependents WHERE alias_kind = 'artist' AND alias_id = new.id;
END;
CREATE TRIGGER catalog_artist_delete AFTER DELETE ON artists BEGIN
    INSERT INTO catalog_reindex VALUES ('artist', old.id);
END;
CREATE TRIGGER catalog_credit_insert AFTER INSERT ON recording_credits BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', new.recording_id);
    INSERT INTO catalog_reindex
        SELECT DISTINCT 'release', rt.release_id FROM release_tracks rt
        WHERE rt.recording_id = new.recording_id;
END;
CREATE TRIGGER catalog_credit_update AFTER UPDATE OF recording_id, artist_id ON recording_credits BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', old.recording_id);
    INSERT INTO catalog_reindex SELECT 'recording', new.recording_id WHERE new.recording_id <> old.recording_id;
    INSERT INTO catalog_reindex
        SELECT DISTINCT 'release', rt.release_id FROM release_tracks rt
        WHERE rt.recording_id IN (old.recording_id, new.recording_id);
END;
CREATE TRIGGER catalog_credit_delete AFTER DELETE ON recording_credits BEGIN
    INSERT INTO catalog_reindex VALUES ('recording', old.recording_id);
    INSERT INTO catalog_reindex
        SELECT DISTINCT 'release', rt.release_id FROM release_tracks rt
        WHERE rt.recording_id = old.recording_id;
END;
CREATE TRIGGER catalog_alias_insert AFTER INSERT ON names BEGIN
    INSERT INTO catalog_reindex
        SELECT DISTINCT kind, entity_id FROM catalog_alias_dependents WHERE alias_kind = new.kind AND alias_id = new.entity_id;
END;
CREATE TRIGGER catalog_alias_update AFTER UPDATE OF kind, entity_id, search_key ON names BEGIN
    INSERT INTO catalog_reindex
        SELECT DISTINCT kind, entity_id FROM catalog_alias_dependents
        WHERE (alias_kind = old.kind AND alias_id = old.entity_id) OR (alias_kind = new.kind AND alias_id = new.entity_id);
END;
CREATE TRIGGER catalog_alias_delete AFTER DELETE ON names BEGIN
    INSERT INTO catalog_reindex
        SELECT DISTINCT kind, entity_id FROM catalog_alias_dependents WHERE alias_kind = old.kind AND alias_id = old.entity_id;
END;

CREATE TRIGGER catalog_release_insert AFTER INSERT ON releases BEGIN
    INSERT INTO catalog_reindex VALUES ('release', new.id);
END;
CREATE TRIGGER catalog_release_update AFTER UPDATE OF group_id ON releases BEGIN
    INSERT INTO catalog_reindex VALUES ('release', old.id);
    INSERT INTO catalog_reindex SELECT 'release', new.id WHERE new.group_id <> old.group_id;
END;
CREATE TRIGGER catalog_release_delete AFTER DELETE ON releases BEGIN
    INSERT INTO catalog_reindex VALUES ('release', old.id);
END;
CREATE TRIGGER catalog_group_reindex AFTER UPDATE OF sort_key ON release_groups BEGIN
    INSERT INTO catalog_reindex SELECT 'release', id FROM releases WHERE group_id = new.id;
END;
CREATE TRIGGER catalog_release_track_insert AFTER INSERT ON release_tracks BEGIN
    INSERT INTO catalog_reindex VALUES ('release', new.release_id);
END;
CREATE TRIGGER catalog_release_track_update AFTER UPDATE OF release_id, recording_id ON release_tracks BEGIN
    INSERT INTO catalog_reindex VALUES ('release', old.release_id);
    INSERT INTO catalog_reindex VALUES ('release', new.release_id);
END;
CREATE TRIGGER catalog_release_track_delete AFTER DELETE ON release_tracks BEGIN
    INSERT INTO catalog_reindex VALUES ('release', old.release_id);
END;

INSERT INTO catalog_search_documents (kind, entity_id)
    SELECT kind, entity_id FROM catalog_search_forms WHERE kind = 'release';
INSERT INTO catalog_search_index (rowid, canonical, aliases)
    SELECT d.row_id, f.canonical, f.aliases FROM catalog_search_forms f
    JOIN catalog_search_documents d ON d.kind = f.kind AND d.entity_id = f.entity_id
    WHERE f.kind = 'release';
