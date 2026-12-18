-- A profile-local index of the existing sync projection, not the seed database.
CREATE VIRTUAL TABLE cached_catalog_search USING fts5(
  kind UNINDEXED, entity_id UNINDEXED, title, credits,
  tokenize='unicode61 remove_diacritics 2'
);
INSERT INTO cached_catalog_search(rowid,kind,entity_id,title,credits)
SELECT rowid,kind,entity_id,
       coalesce(json_extract(payload,'$.title'),json_extract(payload,'$.name'),''),
       coalesce((SELECT group_concat(json_extract(value,'$.name'),' ') FROM json_each(payload,'$.artists')),'')
       || ' ' || coalesce((SELECT group_concat(value,' ') FROM json_each(payload,'$.alias_names')),'')
       || ' ' || coalesce(json_extract(payload,'$.metadata.artist_label'),'')
FROM cached_entities
WHERE kind IN ('recording','artist','release');

CREATE TRIGGER cached_catalog_search_insert AFTER INSERT ON cached_entities
WHEN new.kind IN ('recording','artist','release')
BEGIN
  INSERT INTO cached_catalog_search(rowid,kind,entity_id,title,credits)
  VALUES (new.rowid,new.kind,new.entity_id,
    coalesce(json_extract(new.payload,'$.title'),json_extract(new.payload,'$.name'),''),
    coalesce((SELECT group_concat(json_extract(value,'$.name'),' ') FROM json_each(new.payload,'$.artists')),'')
    || ' ' || coalesce((SELECT group_concat(value,' ') FROM json_each(new.payload,'$.alias_names')),'')
    || ' ' || coalesce(json_extract(new.payload,'$.metadata.artist_label'),''));
END;
CREATE TRIGGER cached_catalog_search_delete AFTER DELETE ON cached_entities
WHEN old.kind IN ('recording','artist','release')
BEGIN
  DELETE FROM cached_catalog_search WHERE rowid=old.rowid;
END;
CREATE TRIGGER cached_catalog_search_update AFTER UPDATE ON cached_entities
WHEN old.kind IN ('recording','artist','release') OR new.kind IN ('recording','artist','release')
BEGIN
  DELETE FROM cached_catalog_search WHERE rowid=old.rowid;
  INSERT INTO cached_catalog_search(rowid,kind,entity_id,title,credits)
  SELECT new.rowid,new.kind,new.entity_id,
    coalesce(json_extract(new.payload,'$.title'),json_extract(new.payload,'$.name'),''),
    coalesce((SELECT group_concat(json_extract(value,'$.name'),' ') FROM json_each(new.payload,'$.artists')),'')
    || ' ' || coalesce((SELECT group_concat(value,' ') FROM json_each(new.payload,'$.alias_names')),'')
    || ' ' || coalesce(json_extract(new.payload,'$.metadata.artist_label'),'')
  WHERE new.kind IN ('recording','artist','release');
END;
