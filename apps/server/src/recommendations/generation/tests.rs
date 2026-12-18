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
