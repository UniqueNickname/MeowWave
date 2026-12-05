use std::{path::Path, time::Duration};

use sqlx::{
    migrate::Migrator,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    SqlitePool,
};

static MIGRATIONS: Migrator = sqlx::migrate!();

pub fn sqlite_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
}

pub async fn open_database(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    let database = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlite_options(path))
        .await?;
    MIGRATIONS.run(&database).await?;
    crate::sync::backfill_playback_attempts(&database).await?;
    crate::sync::backfill_listening_daily(&database).await?;
    Ok(database)
}
