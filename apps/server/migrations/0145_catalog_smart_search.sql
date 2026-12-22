-- Supplemental local index; the primary exact/prefix FTS remains unchanged.
CREATE VIRTUAL TABLE catalog_smart_index USING fts5(canonical, aliases, tokenize='trigram');
INSERT INTO catalog_smart_index(rowid, canonical, aliases)
    SELECT rowid, substr(canonical, 1, 512), substr(aliases, 1, 512) FROM catalog_search_index;
CREATE TABLE catalog_smart_revision (singleton INTEGER PRIMARY KEY CHECK(singleton=1), revision INTEGER NOT NULL) STRICT;
INSERT INTO catalog_smart_revision VALUES (1, 1);
DROP TRIGGER catalog_reindex_entity;
CREATE TRIGGER catalog_reindex_entity INSTEAD OF INSERT ON catalog_reindex BEGIN
    UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1;
    INSERT INTO catalog_search_documents (kind, entity_id)
        SELECT kind, entity_id FROM catalog_search_forms
        WHERE kind = new.kind AND entity_id = new.entity_id
        ON CONFLICT (kind, entity_id) DO NOTHING;
    DELETE FROM catalog_smart_index WHERE rowid = (
        SELECT row_id FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id
    );
    DELETE FROM catalog_search_index WHERE rowid = (
        SELECT row_id FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id
    );
    INSERT INTO catalog_search_index (rowid, canonical, aliases)
        SELECT d.row_id, f.canonical, f.aliases FROM catalog_search_forms f
        JOIN catalog_search_documents d ON d.kind = f.kind AND d.entity_id = f.entity_id
        WHERE f.kind = new.kind AND f.entity_id = new.entity_id;
    INSERT INTO catalog_smart_index(rowid, canonical, aliases)
        SELECT rowid, substr(canonical, 1, 512), substr(aliases, 1, 512) FROM catalog_search_index
        WHERE rowid = (SELECT row_id FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id);
    DELETE FROM catalog_search_documents WHERE kind = new.kind AND entity_id = new.entity_id
        AND NOT EXISTS (SELECT 1 FROM catalog_search_forms WHERE kind = new.kind AND entity_id = new.entity_id);
END;

CREATE TRIGGER catalog_smart_artists_insert AFTER INSERT ON artist_identity_members
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_artists_update AFTER UPDATE ON artist_identity_members
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_artists_delete AFTER DELETE ON artist_identity_members
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_archive_insert AFTER INSERT ON admin_catalog_entities
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_archive_update AFTER UPDATE ON admin_catalog_entities
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_archive_delete AFTER DELETE ON admin_catalog_entities
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_policy_insert AFTER INSERT ON central_source_policy
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_policy_update AFTER UPDATE ON central_source_policy
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;

CREATE TRIGGER catalog_smart_policy_delete AFTER DELETE ON central_source_policy
BEGIN UPDATE catalog_smart_revision SET revision=revision+1 WHERE singleton=1; END;
