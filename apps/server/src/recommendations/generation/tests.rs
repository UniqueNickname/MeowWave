use super::*;
use sqlx::Connection;
use std::path::Path;

async fn fixture(root: &Path, id: &str, featured: bool) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(root.join(format!("catalog-{id}.sqlite")))
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&options).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../scripts/catalog_import/schema.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO manifest VALUES(1, ?)")
        .bind(json!({"snapshot_id": id, "format_version": 1, "state": "ready"}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO artist(id,external_id) VALUES (1,'cccccccccccccccccccccc');
         INSERT INTO track(id,external_id,title,search_title,artist_id,unknown) VALUES
           (1,'aaaaaaaaaaaaaaaaaaaaaa','A','a',1,0),
           (2,'bbbbbbbbbbbbbbbbbbbbbb','B','b',1,0);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    if featured {
        sqlx::query("INSERT INTO audio_features(track_id,energy) VALUES(1,0.0)")
            .execute(&mut db)
            .await
            .unwrap();
    }
    db.close().await.unwrap();
    std::fs::write(
        root.join("current.json"),
        json!({"snapshot_id":id}).to_string(),
    )
    .unwrap();
}

#[tokio::test]
async fn one_handle_pins_observations_after_the_selector_changes() {
    let root = tempfile::tempdir().unwrap();
    let original = "a".repeat(64);
    let newer = "b".repeat(64);
    fixture(root.path(), &original, true).await;
    let mut pinned = Snapshot::open(root.path()).await.unwrap();
    fixture(root.path(), &newer, false).await;
    let seed = "seed".to_string();
    let links = std::collections::BTreeMap::from([(seed.clone(), "aaaaaaaaaaaaaaaaaaaaaa".into())]);
    let observation = inspect(&mut pinned, std::slice::from_ref(&seed), &links)
        .await
        .unwrap();
    assert_eq!(observation["generation"], original);
    assert_eq!(observation["status"], "observed");
    assert_eq!(observation["feature_rows"], 1);
    assert_eq!(observation["artist_context_rows"], 1);
    let mut next = Snapshot::open(root.path()).await.unwrap();
    let missing = inspect(&mut next, std::slice::from_ref(&seed), &links)
        .await
        .unwrap();
    assert_eq!(missing["generation"], newer);
    assert_eq!(missing["status"], "missing_features");
    let no_link = inspect(&mut next, &[seed], &Default::default())
        .await
        .unwrap();
    assert_eq!(no_link["status"], "missing_link");
    sqlx::query("PRAGMA query_only=OFF")
        .execute(&mut next.db)
        .await
        .unwrap();
    // Read-only open still prevents a change after a user-local flag is toggled.
    assert!(sqlx::query("DROP TABLE track")
        .execute(&mut next.db)
        .await
        .is_err());
}

#[tokio::test]
async fn optional_raw_measurements_follow_verified_links_and_selected_generation() {
    let root = tempfile::tempdir().unwrap();
    let original = "a".repeat(64);
    let next = "b".repeat(64);
    let catalog = root.path().join("catalog");
    std::fs::create_dir(&catalog).unwrap();
    fixture(&catalog, &original, true).await;
    let database = crate::open_database(&root.path().join("server.sqlite"))
        .await
        .unwrap();
    let mut db = database.acquire().await.unwrap();
    const SEED: &str = "00000000-0000-4000-8000-000000000001";
    const OTHER: &str = "00000000-0000-4000-8000-000000000002";
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
         VALUES (?,'Seed','seed','master',0,1),(?,'Other','other','master',0,1)",
    )
    .bind(SEED)
    .bind(OTHER)
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified)
         VALUES ('spotify','recording','aaaaaaaaaaaaaaaaaaaaaa',?,1),
                ('spotify','recording','bbbbbbbbbbbbbbbbbbbbbb',?,0)",
    )
    .bind(SEED)
    .bind(OTHER)
    .execute(&mut *db)
    .await
    .unwrap();
    let selection = || [SEED, OTHER].into_iter();
    assert!(thematic_measurements_at(&mut db, selection(), None)
        .await
        .is_empty());

    let first = thematic_measurements_at(&mut db, selection(), Some(&catalog)).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[SEED].energy, Some(0.0));

    fixture(&catalog, &next, false).await;
    assert!(
        thematic_measurements_at(&mut db, selection(), Some(&catalog))
            .await
            .is_empty()
    );
    std::fs::write(
        catalog.join("current.json"),
        json!({"snapshot_id": original}).to_string(),
    )
    .unwrap();
    let rolled_back = thematic_measurements_at(&mut db, selection(), Some(&catalog)).await;
    assert_eq!(rolled_back.len(), 1);
    assert_eq!(rolled_back[SEED].energy, Some(0.0));

    sqlx::query("UPDATE catalog_external_ids SET verified=0 WHERE recording_id=?")
        .bind(SEED)
        .execute(&mut *db)
        .await
        .unwrap();
    assert!(
        thematic_measurements_at(&mut db, selection(), Some(&catalog))
            .await
            .is_empty()
    );
}
