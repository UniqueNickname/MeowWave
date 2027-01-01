use std::{io::Write, path::Path};

use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use tokio::sync::OnceCell;

use super::{open_database, MIGRATIONS};

// Only for new, empty test profiles. Migration 65 creates a per-profile
// inventory token, so each copy runs that migration and all later ones.
pub(crate) async fn create(path: &Path) -> SqliteConnection {
    static TEMPLATE: OnceCell<Vec<u8>> = OnceCell::const_new();
    let bytes = TEMPLATE
        .get_or_init(|| async {
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("template.sqlite");
            let options = SqliteConnectOptions::new()
                .filename(&file)
                .create_if_missing(true);
            let mut db = SqliteConnection::connect_with(&options).await.unwrap();
            MIGRATIONS.run_to(64, &mut db).await.unwrap();
            db.close().await.unwrap();
            std::fs::read(file).unwrap()
        })
        .await;
    std::fs::File::create_new(path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
    open_database(path).await.unwrap()
}

#[tokio::test]
async fn inventory_tokens_are_unique_and_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("first.sqlite");
    let mut first = create(&path).await;
    let mut second = create(&dir.path().join("second.sqlite")).await;
    let token = "SELECT token FROM download_inventory_stamp";
    let a: String = sqlx::query_scalar(token)
        .fetch_one(&mut first)
        .await
        .unwrap();
    let b: String = sqlx::query_scalar(token)
        .fetch_one(&mut second)
        .await
        .unwrap();
    assert_ne!(a, b);
    first.close().await.unwrap();
    let mut reopened = open_database(&path).await.unwrap();
    let saved: String = sqlx::query_scalar(token)
        .fetch_one(&mut reopened)
        .await
        .unwrap();
    assert_eq!(saved, a);
}
