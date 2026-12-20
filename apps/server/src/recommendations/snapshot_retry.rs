use crate::auth::AuthFailure;
use std::future::Future;

// A concurrent writer can invalidate an SQLite WAL snapshot before its first
// write. Retry the whole read/compute/publish sequence, not the stale write.
// Existing receipt and revision checks are repeated on the new snapshot.
pub(crate) async fn retry_snapshot<T, F>(attempt: impl Fn(bool) -> F) -> Result<T, AuthFailure>
where
    F: Future<Output = Result<T, AuthFailure>>,
{
    match attempt(true).await {
        Err(AuthFailure::DatabaseSnapshotBusy) => {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            attempt(false).await
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};

    #[tokio::test]
    async fn retry_keeps_writer_free_during_read_and_uses_a_fresh_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let options = SqliteConnectOptions::new()
            .filename(directory.path().join("test.sqlite"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal);
        let database = SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE fixture (value INTEGER); INSERT INTO fixture VALUES (1);")
            .execute(&database)
            .await
            .unwrap();

        async fn read_and_publish(
            database: &sqlx::SqlitePool,
            first: bool,
        ) -> Result<i64, AuthFailure> {
            let mut transaction = database.begin().await?;
            let value: i64 = sqlx::query_scalar("SELECT value FROM fixture")
                .fetch_one(&mut *transaction)
                .await?;
            if first {
                // A separate connection can write while the expensive reader runs.
                sqlx::query("UPDATE fixture SET value=2")
                    .execute(database)
                    .await?;
            }
            sqlx::query("UPDATE fixture SET value=?")
                .bind(value + 1)
                .execute(&mut *transaction)
                .await?;
            transaction.commit().await?;
            Ok(value)
        }

        assert_eq!(
            retry_snapshot(|first| read_and_publish(&database, first))
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT value FROM fixture")
                .fetch_one(&database)
                .await
                .unwrap(),
            3
        );
    }
}
