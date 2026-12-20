use std::path::Path;

use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use sqlx::{sqlite::SqliteConnectOptions, Connection};

use super::*;

const REF_TRACK: &str = "AAAAAAAAAAAAAAAAAAAAA1";
const REF_TRACK_2: &str = "AAAAAAAAAAAAAAAAAAAAA2";
const REF_ARTIST: &str = "BBBBBBBBBBBBBBBBBBBBB1";
const REF_ALBUM: &str = "CCCCCCCCCCCCCCCCCCCCC1";

async fn fixture(root: &Path, symbol: char) {
    let id = symbol.to_string().repeat(64);
    let mut db = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(root.join(format!("catalog-{id}.sqlite")))
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../../scripts/catalog_import/schema.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO manifest VALUES (1,?)")
        .bind(serde_json::json!({"snapshot_id":id,"format_version":1,"state":"ready"}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO artist(id,external_id,title,search_title) VALUES (1,?,'東京奏者','東京奏者')",
    )
    .bind(REF_ARTIST)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO album(id,external_id,title,search_title) VALUES (1,?,'Café 東京','café 東京')",
    )
    .bind(REF_ALBUM)
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track(external_id,title,search_title,isrc,artist_id,album_id,artist_display,album_display,artist_search,album_search,unknown)
        VALUES (?,'Café 東京','café 東京','USABC2600001',1,1,'東京奏者','Café 東京','東京奏者','café 東京',0),
               (?,'Café Север','café север',NULL,1,1,'東京奏者','Café 東京','東京奏者','café 東京',0)")
        .bind(REF_TRACK).bind(REF_TRACK_2).execute(&mut db).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../../scripts/catalog_import/indexes.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    db.close().await.unwrap();
    std::fs::write(
        root.join("current.json"),
        serde_json::json!({"snapshot_id":id}).to_string(),
    )
    .unwrap();
}

async fn read(
    catalog: &Catalog,
    query: &str,
    kind: Option<SearchKind>,
    limit: u16,
    cursor: Option<String>,
) -> Result<SearchPage, AuthFailure> {
    let mut db = catalog.database.acquire().await.unwrap();
    search(
        catalog,
        &mut db,
        "account",
        SearchQuery {
            q: query.into(),
            kind,
            cursor,
            limit: Some(limit),
            external: None,
            local: Some(true),
        },
        &fts_query(query).unwrap(),
        limit,
    )
    .await
}

#[tokio::test]
async fn seed_queries_cover_unicode_exact_identity_and_an_indexed_bounded_path() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path(), 'a').await;
    let mut db = Snapshot::open(root.path()).await.unwrap();
    let matched = seed_hits(&mut db, None, &fts_query("CAFE 東").unwrap(), None)
        .await
        .unwrap();
    assert!(matched.iter().any(|m| m.external_id == REF_TRACK));
    assert!(matched.iter().any(|m| m.external_id == REF_ALBUM));
    let artist = seed_hits(
        &mut db,
        Some(SearchKind::Artist),
        &fts_query("東京").unwrap(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(artist[0].external_id, REF_ARTIST);
    let cyrillic = seed_hits(
        &mut db,
        Some(SearchKind::Recording),
        &fts_query("СЕВ").unwrap(),
        None,
    )
    .await
    .unwrap();
    assert_eq!(cyrillic[0].external_id, REF_TRACK_2);
    let quoted = seed_hits(
        &mut db,
        Some(SearchKind::Recording),
        &fts_query("Café OR").unwrap(),
        None,
    )
    .await
    .unwrap();
    assert!(quoted.is_empty());
    let isrc = "usabc2600001";
    let exact = seed_hits(
        &mut db,
        None,
        &fts_query(isrc).unwrap(),
        Exact::parse(isrc).as_ref(),
    )
    .await
    .unwrap();
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].external_id, REF_TRACK);
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN WITH bounded AS MATERIALIZED
         (SELECT rowid FROM track_fts WHERE track_fts MATCH ?1 ORDER BY rowid LIMIT 64)
         SELECT t.title FROM track t JOIN bounded b ON t.id=b.rowid",
    )
    .bind("\"cafe\"*")
    .fetch_all(&mut db.db)
    .await
    .unwrap();
    assert!(plan
        .iter()
        .any(|(_, _, _, d)| d.contains("VIRTUAL TABLE INDEX")));
    assert!(plan
        .iter()
        .any(|(_, _, _, d)| d.contains("USING INTEGER PRIMARY KEY")));
    assert!(!plan.iter().any(|(_, _, _, d)| d == "SCAN t"));
}

#[tokio::test]
async fn mixed_pages_deduplicate_verified_redirects_and_do_not_write() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path(), 'a').await;
    let db = crate::open_database(&root.path().join("main.sqlite"))
        .await
        .unwrap();
    let (router, mut catalog) =
        super::super::super::router(db.clone(), XChaCha20Poly1305::new(&[1; 32].into()));
    drop(router);
    Arc::get_mut(&mut catalog).unwrap().local_identity =
        super::super::super::local_identity::Runtime::for_snapshot_test(root.path().to_owned());
    let [old_id, live_id] = std::array::from_fn::<_, 2, _>(|_| Uuid::new_v4());
    for (id, title, merged) in [
        (live_id, "Café 東京", None),
        (old_id, "Former", Some(live_id)),
    ] {
        sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision,merged_to) VALUES (?,?,?,'unknown',0,1,?)")
            .bind(id.to_string()).bind(title).bind(search_key(title)).bind(merged.map(|id| id.to_string())).execute(&db).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
        VALUES ('spotify','recording',?,?,1)",
    )
    .bind(REF_TRACK)
    .bind(old_id.to_string())
    .execute(&db)
    .await
    .unwrap();
    let first = read(&catalog, "cafe", Some(SearchKind::Recording), 1, None)
        .await
        .unwrap();
    assert!(matches!(&first.items[0],SearchItem::Recording { recording } if recording.id==live_id));
    assert_eq!(first.snapshot_status, Some("ready"));
    let cursor = first.next_cursor.clone().unwrap();
    let second = read(
        &catalog,
        "cafe",
        Some(SearchKind::Recording),
        1,
        Some(cursor.clone()),
    )
    .await
    .unwrap();
    assert!(
        matches!(&second.items[0],SearchItem::CatalogOnly { entry } if entry.external_id==REF_TRACK_2)
    );
    assert!(!second.has_more);
    let exact = read(&catalog, REF_TRACK, None, 10, None).await.unwrap();
    assert!(
        matches!(&exact.items[..],[SearchItem::Recording { recording }] if recording.id==live_id)
    );
    fixture(root.path(), 'b').await;
    assert!(matches!(
        read(
            &catalog,
            "cafe",
            Some(SearchKind::Recording),
            1,
            Some(cursor)
        )
        .await,
        Err(AuthFailure::CursorExpired)
    ));
    std::fs::write(root.path().join("current.json"), "{}").unwrap();
    let broken = read(&catalog, "cafe", Some(SearchKind::Recording), 1, None)
        .await
        .unwrap();
    assert_eq!(broken.snapshot_status, Some("unavailable"));
    assert!(
        matches!(&broken.items[0],SearchItem::Recording { recording } if recording.id==live_id)
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[tokio::test]
async fn occupied_snapshot_readers_keep_canonical_search_working() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path(), 'a').await;
    let db = crate::open_database(&root.path().join("main.sqlite"))
        .await
        .unwrap();
    let (router, mut catalog) =
        super::super::super::router(db.clone(), XChaCha20Poly1305::new(&[1; 32].into()));
    drop(router);
    Arc::get_mut(&mut catalog).unwrap().local_identity =
        super::super::super::local_identity::Runtime::for_snapshot_test(root.path().to_owned());
    let canonical_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
         VALUES (?,'Café Local','cafe local','unknown',0,1)",
    )
    .bind(canonical_id.to_string())
    .execute(&db)
    .await
    .unwrap();

    let permits: Vec<_> = (0..4)
        .map(|_| catalog.local_identity.search_permit().unwrap())
        .collect();
    assert!(catalog.local_identity.search_permit().is_err());
    let busy = read(&catalog, "cafe", Some(SearchKind::Recording), 20, None)
        .await
        .unwrap();
    assert_eq!(busy.snapshot_status, Some("unavailable"));
    assert!(matches!(
        busy.items.as_slice(),
        [SearchItem::Recording { recording }] if recording.id == canonical_id
    ));
    drop(permits);

    let ready = read(&catalog, "cafe", Some(SearchKind::Recording), 20, None)
        .await
        .unwrap();
    assert_eq!(ready.snapshot_status, Some("ready"));
    assert!(ready
        .items
        .iter()
        .any(|i| matches!(i, SearchItem::CatalogOnly { entry } if entry.external_id == REF_TRACK)));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn snapshot_artist_search_keeps_the_provider_identity_and_does_not_switch_discographies() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path(), 'd').await;
    let db = crate::open_database(&root.path().join("main.sqlite"))
        .await
        .unwrap();
    let (router, mut catalog) =
        super::super::super::router(db.clone(), XChaCha20Poly1305::new(&[1; 32].into()));
    drop(router);
    Arc::get_mut(&mut catalog).unwrap().local_identity =
        super::super::super::local_identity::Runtime::for_snapshot_test(root.path().to_owned());
    let canonical = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO artists(id,name,sort_key,created_at) VALUES (?,'東京奏者','東京奏者',0)",
    )
    .bind(&canonical)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO discovery_artist_identities(discovery_id,artist_id) VALUES ('123',?)")
        .bind(&canonical)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO local_catalog_artist_ids VALUES ('spotify',?,?)")
        .bind(REF_ARTIST)
        .bind(&canonical)
        .execute(&db)
        .await
        .unwrap();

    for query in ["東京奏者", REF_ARTIST] {
        let found = read(&catalog, query, Some(SearchKind::Artist), 10, None)
            .await
            .unwrap();
        assert!(
            matches!(found.items.first(), Some(SearchItem::CatalogOnly { entry })
            if entry.entity=="artist" && entry.external_id==REF_ARTIST)
        );
        if query == REF_ARTIST {
            assert_eq!(found.items.len(), 1);
        }
    }
}

#[tokio::test]
async fn namespaced_mbid_only_resolves_verified_recording_ids_and_redirects() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("mbid.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin().await.unwrap();
    let source = "11111111-1111-4111-8111-111111111111";
    let target = "22222222-2222-4222-8222-222222222222";
    let mbid = "33333333-3333-4333-8333-333333333333";
    for id in [source, target, mbid] {
        sqlx::query(
            "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
                    VALUES (?,'Tokyo song','tokyo song','original',1,1)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id)
                VALUES ('musicbrainz','recording',?,?)",
    )
    .bind(mbid)
    .bind(source)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
        .bind(target)
        .bind(source)
        .execute(&mut *tx)
        .await
        .unwrap();
    let query = format!("mbid:{mbid}");
    let exact = Exact::parse(&query);
    assert!(matches!(exact, Some(Exact::RecordingMbid(_))));
    let hits = canonical_exact(&mut tx, exact.as_ref(), Some("recording"))
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].entity_id, target);
    let unrelated = canonical_exact(&mut tx, Exact::parse(mbid).as_ref(), Some("recording"))
        .await
        .unwrap();
    assert_eq!(unrelated[0].entity_id, mbid);
}
