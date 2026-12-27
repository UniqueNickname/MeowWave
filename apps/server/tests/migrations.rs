use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[path = "migrations/sync_and_listening.rs"]
mod sync_and_listening;

#[path = "migrations/catalog_and_accounts.rs"]
mod catalog_and_accounts;

#[path = "migrations/embeddings.rs"]
mod embeddings;

#[tokio::test]
async fn accepts_only_the_known_crlf_variant_of_hitmos_mirrors() {
    use sha2::{Digest, Sha384};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("server.sqlite");
    let database = open_database(&path).await.unwrap();
    let sql = include_str!("../migrations/0175_hitmos_mirrors.sql");
    let crlf = sql.replace('\n', "\r\n");
    let update = "UPDATE _sqlx_migrations SET checksum = ? WHERE version = 175";
    sqlx::query(update)
        .bind(Sha384::digest(crlf).to_vec())
        .execute(&database)
        .await
        .unwrap();
    database.close().await;

    let reopened = open_database(&path).await.unwrap();
    sqlx::query(update)
        .bind(Sha384::digest("different SQL").to_vec())
        .execute(&reopened)
        .await
        .unwrap();
    reopened.close().await;
    assert!(matches!(
        open_database(&path).await,
        Err(sqlx::Error::Migrate(error))
            if matches!(*error, sqlx::migrate::MigrateError::VersionMismatch(175))
    ));
}
