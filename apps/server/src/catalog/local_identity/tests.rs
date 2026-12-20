use serde_json::json;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqlitePool};
use tempfile::TempDir;

use super::*;

const FIRST: &str = "AAAAAAAAAAAAAAAAAAAAA1";
const SECOND: &str = "AAAAAAAAAAAAAAAAAAAAA2";
const ARTIST: &str = "BBBBBBBBBBBBBBBBBBBBB1";
const ALBUM: &str = "CCCCCCCCCCCCCCCCCCCCC1";
const ISRC: &str = "USABC2600001";

fn row() -> snapshot::Row {
    snapshot::Row {
        title: "Кот 東京".into(),
        artist_id: Some(ARTIST.into()),
        artist_display: Some("Example".into()),
        album_id: Some(ALBUM.into()),
        album_display: Some("Test album".into()),
        isrc: Some(ISRC.into()),
        duration_ms: Some(120_000),
        explicit: Some(false),
    }
}

fn seed() -> Seed {
    Seed::Found(row())
}

fn reference(key: &str) -> RecordingRef {
    RecordingRef::Catalog {
        namespace: Namespace::Spotify,
        external_id: key.into(),
    }
}

async fn database() -> (TempDir, SqlitePool) {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("main.sqlite"))
        .await
        .unwrap();
    (root, db)
}

async fn resolve(pool: &SqlitePool, key: &str, seed: Seed, write: bool) -> ResultItem {
    let mut tx = pool
        .begin_with(if write { "BEGIN IMMEDIATE" } else { "BEGIN" })
        .await
        .unwrap();
    let item = resolve_one(&mut tx, &reference(key), seed, Some("fixture"), write)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    item
}

fn uuid(item: ResultItem) -> Uuid {
    let ResultItem::Canonical { recording, .. } = item else {
        panic!("expected canonical track")
    };
    recording.id
}

async fn table_counts(db: &SqlitePool) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings), (SELECT count(*) FROM artists),
        (SELECT count(*) FROM releases), (SELECT count(*) FROM release_tracks),
        (SELECT count(*) FROM change_log WHERE scope='catalog')",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

#[tokio::test]
async fn snapshot_uses_published_manifest_and_read_only_exact_lookup() {
    let root = tempfile::tempdir().unwrap();
    let id = "a".repeat(64);
    let selector = root.path().join("current.json");
    let mut raw = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(root.path().join(format!("catalog-{id}.sqlite")))
            .create_if_missing(true),
    )
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../scripts/catalog_import/schema.sql"
    ))
    .execute(&mut raw)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../scripts/catalog_import/indexes.sql"
    ))
    .execute(&mut raw)
    .await
    .unwrap();
    sqlx::query("INSERT INTO manifest VALUES (1, ?)")
        .bind(json!({"snapshot_id":id,"format_version":1,"state":"ready"}).to_string())
        .execute(&mut raw)
        .await
        .unwrap();
    sqlx::query("INSERT INTO artist(id,external_id,title) VALUES (1,?,'Example')")
        .bind(ARTIST)
        .execute(&mut raw)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track(external_id,title,search_title,isrc,artist_id,artist_display,unknown)
        VALUES (?,'Кот 東京','кот 東京',?,1,'Example',0), (?,'Other','other',?,1,'Example',0)",
    )
    .bind(FIRST)
    .bind(ISRC)
    .bind(SECOND)
    .bind(ISRC)
    .execute(&mut raw)
    .await
    .unwrap();
    raw.close().await.unwrap();
    for wrong in ["../outside", "notanid", &"b".repeat(64)] {
        std::fs::write(&selector, json!({"snapshot_id":wrong}).to_string()).unwrap();
        assert!(snapshot::Snapshot::open(root.path()).await.is_none());
    }
    std::fs::write(&selector, json!({"snapshot_id":id}).to_string()).unwrap();
    let mut view = snapshot::Snapshot::open(root.path()).await.unwrap();
    assert_eq!(id, view.id);
    assert_eq!("Кот 東京", view.track(FIRST).await.unwrap().unwrap().title);
    assert!(view.track(&FIRST.to_lowercase()).await.unwrap().is_none());
    assert!(!view.unique_isrc(ISRC).await.unwrap());
    assert!(view
        .track("DDDDDDDDDDDDDDDDDDDDD1")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn preview_and_offline_retry_do_not_copy_snapshot_rows_into_sync() {
    let (_root, db) = database().await;
    assert!(matches!(
        resolve(&db, FIRST, seed(), false).await,
        ResultItem::CatalogOnly { .. }
    ));
    assert!(matches!(
        resolve(&db, FIRST, Seed::Unavailable, true).await,
        ResultItem::SnapshotUnavailable
    ));
    assert_eq!(table_counts(&db).await, (0, 0, 0, 0, 0));
    let data = resolve(&db, FIRST, seed(), true).await;
    match &data {
        ResultItem::Canonical {
            recording,
            revision: 1,
            provisional: true,
        } => {
            assert_eq!(recording.title, "Кот 東京");
            assert_eq!(recording.artists.len(), 1);
            assert_eq!(recording.duration_ms, Some(120_000));
            assert_eq!(recording.version_kind, "unknown");
            assert!(recording.position.is_none() && recording.disc.is_none());
        }
        _ => panic!("expected provisional recording"),
    }
    let id = uuid(data);
    assert_eq!(id, uuid(resolve(&db, FIRST, Seed::Unavailable, true).await));
    assert_eq!(table_counts(&db).await, (1, 1, 0, 0, 1));
    let serialized = serde_json::to_value(Item {
        reference: reference(FIRST),
        result: resolve(&db, FIRST, Seed::Unavailable, false).await,
    })
    .unwrap();
    assert_eq!(serialized["ref"]["external_id"], FIRST);
    assert_eq!(serialized["recording"]["id"], id.to_string());
    assert!(serialized.get("source").is_none());
}

#[tokio::test]
async fn concurrent_first_actions_share_one_recording_and_artist() {
    let (_root, db) = database().await;
    let (left, right) = tokio::join!(
        resolve(&db, FIRST, seed(), true),
        resolve(&db, FIRST, seed(), true)
    );
    assert_eq!(uuid(left), uuid(right));
    let mut second = row();
    second.isrc = None;
    second.title = "Another track".into();
    resolve(&db, SECOND, Seed::Found(second), true).await;
    assert_eq!(table_counts(&db).await, (2, 1, 0, 0, 2));
}

async fn add_existing(db: &SqlitePool) -> Uuid {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let artist = json!([{"name":"Example","artist":{"id":Uuid::new_v4(),"name":"Example"}}]);
    let record = json!({"id":Uuid::new_v4(),"title":"Кот 東京","length":120200,"isrcs":[ISRC],"artist-credit":artist});
    let value = serde_json::from_value(record).unwrap();
    let id = super::super::release_import::recording(&mut tx, &value, &[], 1700000000000)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Uuid::parse_str(&id).unwrap()
}

#[tokio::test]
async fn isrc_is_review_only_for_same_title_artist_and_different_versions() {
    let (_root, db) = database().await;
    let canonical_id = add_existing(&db).await;
    for intent in [false, true] {
        assert!(matches!(
            resolve(&db, FIRST, seed(), intent).await,
            ResultItem::Ambiguous
        ));
    }
    for update in [
        "UPDATE recordings SET version_kind='live'",
        "UPDATE recordings SET duration_ms=400000",
        "UPDATE artists SET name='Someone else'",
    ] {
        sqlx::raw_sql(update).execute(&db).await.unwrap();
        assert!(matches!(
            resolve(&db, FIRST, seed(), true).await,
            ResultItem::Ambiguous
        ));
        sqlx::raw_sql(
            "UPDATE recordings SET version_kind='unknown', duration_ms=120200;
                     UPDATE artists SET name='Example'",
        )
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::raw_sql("INSERT INTO release_groups(id,title,sort_key,type,first_date,date_precision,created_at) VALUES ('g','Other edition','other edition','album',NULL,'unknown',0);
            INSERT INTO releases(id,group_id,title,release_date,date_precision,territory,cover_ref,revision) VALUES ('r','g','Other edition',NULL,'unknown',NULL,NULL,1)")
        .execute(&db).await.unwrap();
    sqlx::query("INSERT INTO release_tracks VALUES ('r',1,1,?)")
        .bind(canonical_id.to_string())
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        resolve(&db, FIRST, seed(), true).await,
        ResultItem::Ambiguous
    ));
    sqlx::raw_sql("DELETE FROM release_tracks; DELETE FROM releases; DELETE FROM release_groups")
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        resolve(&db, FIRST, Seed::Unavailable, false).await,
        ResultItem::SnapshotUnavailable
    ));
    let links: i64 =
        sqlx::query_scalar("SELECT count(*) FROM catalog_external_ids WHERE provider='spotify'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(links, 0);
    // Preexisting exact provider links remain authoritative and stable.
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
                 VALUES ('spotify','recording',?,?,1)",
    )
    .bind(FIRST)
    .bind(canonical_id.to_string())
    .execute(&db)
    .await
    .unwrap();
    assert_eq!(
        uuid(resolve(&db, FIRST, Seed::Unavailable, false).await),
        canonical_id
    );
    assert!(matches!(
        resolve(&db, SECOND, seed(), true).await,
        ResultItem::Ambiguous
    ));
    assert_eq!(table_counts(&db).await, (1, 1, 0, 0, 1));
}

#[tokio::test]
async fn redirect_returns_live_revision_without_rewriting_persisted_references() {
    let (_root, db) = database().await;
    let old = uuid(resolve(&db, FIRST, seed(), true).await);
    let target = add_existing(&db).await;
    // Existing canonical writes own the merge; the resolver only follows it.
    sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
        .bind(target.to_string())
        .bind(old.to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE recordings SET revision=7 WHERE id=?")
        .bind(target.to_string())
        .execute(&db)
        .await
        .unwrap();
    let result = resolve(&db, FIRST, Seed::Unavailable, true).await;
    assert!(matches!(
        result,
        ResultItem::Canonical {
            revision: 7,
            provisional: false,
            ..
        }
    ));
    assert_eq!(uuid(result), target);
    let old_link: String = sqlx::query_scalar(
        "SELECT recording_id FROM catalog_external_ids
        WHERE provider='spotify' AND external_id=?",
    )
    .bind(FIRST)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(old_link, old.to_string());
    assert_eq!(table_counts(&db).await, (2, 2, 0, 0, 2));
}

#[tokio::test]
async fn recommendation_links_abstain_on_provisional_and_conflicting_ids() {
    let (_root, db) = database().await;
    let id = uuid(resolve(&db, FIRST, seed(), true).await);
    let mut conn = db.acquire().await.unwrap();
    let links = |n: Uuid| n.to_string();
    assert!(verified_recommendation_links(&mut conn, &[id])
        .await
        .unwrap()
        .is_empty());

    sqlx::query(
        "UPDATE metadata_evidence SET value=json_set(value,'$.provisional',0)
         WHERE field='local_catalog_ref' AND entity_id=?",
    )
    .bind(links(id))
    .execute(&mut *conn)
    .await
    .unwrap();
    let found = verified_recommendation_links(&mut conn, &[Uuid::nil(), id])
        .await
        .unwrap();
    assert_eq!(found.get(&links(id)).map(String::as_str), Some(FIRST));
    assert_eq!(found.len(), 1);

    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
         VALUES ('spotify','recording',?,?,0)",
    )
    .bind(SECOND)
    .bind(links(id))
    .execute(&mut *conn)
    .await
    .unwrap();
    assert!(verified_recommendation_links(&mut conn, &[id])
        .await
        .unwrap()
        .is_empty());
    assert!(matches!(
        verified_recommendation_links(&mut conn, &[id; 33]).await,
        Err(meowwave_native_music::catalog_snapshot::signals::SignalError::Limit)
    ));
}

#[tokio::test]
#[ignore = "opt-in synthetic identity benchmark"]
async fn benchmark_identity_materialization() {
    use std::time::Instant;
    let (_root, db) = database().await;
    let mut first = Vec::new();
    let mut rewrites = Vec::new();
    for i in 0..100 {
        let external_id = format!("z{i:021}");
        let start = Instant::now();
        let sample = Seed::Found(snapshot::Row {
            title: format!("Fixture {i}"),
            isrc: Some(format!("XXZZZ{i:07}")),
            ..row()
        });
        let canonical_id = uuid(resolve(&db, &external_id, sample, true).await);
        first.push(start.elapsed().as_micros());
        let start = Instant::now();
        assert_eq!(
            uuid(resolve(&db, &external_id, Seed::Unavailable, true).await),
            canonical_id
        );
        rewrites.push(start.elapsed().as_micros());
    }
    first.sort_unstable();
    rewrites.sort_unstable();
    println!(
        "identity_create_p50_us={} identity_create_p95_us={} identity_retry_p50_us={} identity_retry_p95_us={}",
        first[49], first[94], rewrites[49], rewrites[94]
    );
}

#[tokio::test]
async fn only_unresolved_external_references_need_a_snapshot() {
    let (_root, db) = database().await;
    let item = resolve(&db, FIRST, seed(), true).await;
    let known = uuid(item);
    let mut tx = db.begin().await.unwrap();
    let refs = [
        reference(FIRST),
        reference(SECOND),
        RecordingRef::Canonical {
            recording_id: known,
        },
    ];
    assert_eq!(
        snapshot_misses(&mut tx, &refs).await.unwrap(),
        [false, true, false]
    );
    tx.commit().await.unwrap();
    assert_eq!(
        known,
        uuid(resolve(&db, FIRST, Seed::Unavailable, false).await)
    );
}
