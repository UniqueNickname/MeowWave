import pathlib, re, sqlite3, time, statistics
db = sqlite3.connect(':memory:')
db.executescript("""
CREATE TABLE catalog_search_documents(row_id INTEGER PRIMARY KEY,kind TEXT,entity_id TEXT,UNIQUE(kind,entity_id));
CREATE VIRTUAL TABLE catalog_search_index USING fts5(canonical,aliases);
CREATE TABLE artists(id TEXT PRIMARY KEY,name TEXT,sort_key TEXT);
CREATE TABLE recordings(id TEXT PRIMARY KEY,title TEXT,sort_key TEXT);
CREATE TABLE releases(id TEXT PRIMARY KEY,title TEXT,group_id TEXT);
CREATE TABLE release_groups(id TEXT PRIMARY KEY,sort_key TEXT);
CREATE TABLE artist_identity_members(member_id TEXT,canonical_id TEXT);
CREATE TABLE admin_catalog_entities(kind TEXT,entity_id TEXT,archived_at INT);
CREATE TABLE central_source_policy(dummy TEXT);
CREATE VIEW catalog_reindex AS SELECT kind,entity_id FROM catalog_search_documents;
CREATE VIEW catalog_search_forms AS SELECT 'artist' kind,id entity_id,sort_key canonical,'' aliases FROM artists;
CREATE TRIGGER catalog_reindex_entity INSTEAD OF INSERT ON catalog_reindex BEGIN SELECT 1; END;
""")
data=[(i+1, f"id{i}", f"Fictional Artist {i:06}", f"fictional artist {i:06}") for i in range(25000)]
data.extend([(25001,"nirvana","Nirvana","nirvana"),(25002,"japanese","初音ミク世界","初音ミク世界")])
db.executemany("INSERT INTO artists VALUES (?,?,?)",[(id,name,lower) for _,id,name,lower in data])
db.executemany("INSERT INTO catalog_search_documents VALUES (?,'artist',?)",[(i,id) for i,id,_,_ in data])
db.executemany("INSERT INTO catalog_search_index(rowid,canonical,aliases) VALUES (?,?, '')",[(i,lower) for i,_,_,lower in data])
before=db.execute('PRAGMA page_count').fetchone()[0]
db.executescript(pathlib.Path('apps/server/migrations/0137_catalog_smart_search.sql').read_text())
after=db.execute('PRAGMA page_count').fetchone()[0]
source=pathlib.Path('apps/server/src/catalog/search/smart.rs').read_text()
sql=re.search(r'"(WITH relaxed AS MATERIALIZED .*?IS NOT NULL\))",',source,re.S).group(1)
assert any(row[2]=='Nirvana' for row in db.execute(sql,('"sentinel"', '"nir" OR "vna" OR "irv"', None)))
assert any(row[2]=='初音ミク世界' for row in db.execute(sql,('"sentinel"', '"ミク世"', None)))
rev=db.execute('SELECT revision FROM catalog_smart_revision').fetchone()[0]
db.execute("UPDATE artists SET name='Nirvana Redux',sort_key='nirvana redux' WHERE id='nirvana'")
db.execute("INSERT INTO catalog_reindex VALUES ('artist','nirvana')")
assert db.execute('SELECT revision FROM catalog_smart_revision').fetchone()[0]>rev
assert not db.execute('SELECT rowid FROM catalog_smart_index WHERE catalog_smart_index MATCH ?',('"unrelated"',)).fetchall()
assert any(row[2]=='Nirvana Redux' for row in db.execute(sql,('"sentinel"', '"nir" OR "vna" OR "irv"', None)))
db.execute("INSERT INTO admin_catalog_entities VALUES ('artist','nirvana',1)")
assert not any(row[2]=='Nirvana Redux' for row in db.execute(sql,('"sentinel"', '"nir" OR "vna" OR "irv"', None)))
db.execute("DELETE FROM admin_catalog_entities")
def bench(stmt, args):
    times=[]
    for _ in range(300):
        clock=time.perf_counter_ns()
        db.execute(stmt,args).fetchall()
        times.append((time.perf_counter_ns()-clock)/1e6)
    return round(statistics.median(times),3), round(sorted(times)[284],3)
print('sqlite',sqlite3.sqlite_version,'rows',len(data),'additional_index_bytes',(after-before)*db.execute('PRAGMA page_size').fetchone()[0])
print('baseline prefix p50/p95 ms',bench('SELECT rowid FROM catalog_search_index WHERE catalog_search_index MATCH ? LIMIT 144',('"nirv"*',)))
print('supplemental probe p50/p95 ms',bench(sql,('"sentinel"', '"nir" OR "vna" OR "irv"', None)))
