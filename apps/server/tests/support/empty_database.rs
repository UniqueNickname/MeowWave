use std::{borrow::Cow, io::Write, path::Path};

use meowwave_server::{open_database, sqlite_options};
use sqlx::{migrate::Migrator, SqlitePool};
use tokio::sync::OnceCell;

// Share only the empty schema within this test binary. Each test still owns
// its SQLite file, pool, users and signing keys.
pub async fn create(directory: &Path) -> SqlitePool {
    static SCHEMA: OnceCell<Vec<u8>> = OnceCell::const_new();
    let bytes = SCHEMA
        .get_or_init(|| async {
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("template.sqlite");
            let pool = SqlitePool::connect_with(sqlite_options(&path))
                .await
                .unwrap();
            // Migration 0156 creates the unique server identity. Run it and
            // all later migrations on the private copy via open_database.
            let migrations = sqlx::migrate!();
            Migrator {
                migrations: Cow::Owned(
                    migrations
                        .iter()
                        .filter(|m| m.version < 156)
                        .cloned()
                        .collect(),
                ),
                ..Migrator::DEFAULT
            }
            .run(&pool)
            .await
            .unwrap();
            // Close the last connection to checkpoint the WAL before reading.
            pool.close().await;
            std::fs::read(path).unwrap()
        })
        .await;

    let path = directory.join("server.sqlite");
    std::fs::File::create_new(&path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
    let pool = open_database(&path).await.unwrap();
    // The sync epoch was initialized before the snapshot (migration 0087).
    sqlx::query("UPDATE sync_state SET epoch = lower(hex(randomblob(16))) WHERE singleton = 1")
        .execute(&pool)
        .await
        .unwrap();
    pool
}
