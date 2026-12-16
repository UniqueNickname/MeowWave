//! The unpublished lyrics branch originally used migration 54. Main now
//! owns that version; migrate the exact old ledger entry to 55 without
//! rerunning its ALTER TABLE statements or removing any profile data.
use sqlx::SqliteConnection;

use super::MIGRATIONS;

pub(super) async fn reconcile_lyrics_version(
    database: &mut SqliteConnection,
) -> Result<(), sqlx::Error> {
    let ledger: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations')",
    )
    .fetch_one(&mut *database)
    .await?;
    if !ledger {
        return Ok(());
    }
    let Some(migration) = MIGRATIONS.iter().find(|migration| migration.version == 55) else {
        return Ok(());
    };
    // Match the exact previously applied SQL checksum, not just its number.
    // Unknown or failed migrations remain errors for the normal migrator.
    sqlx::query(
        "UPDATE _sqlx_migrations SET version=55
         WHERE version=54 AND success=1 AND checksum=? AND description=?
           AND NOT EXISTS(SELECT 1 FROM _sqlx_migrations WHERE version=55)
           AND (SELECT count(*) FROM pragma_table_info('lyrics_checks')
                WHERE name IN ('last_error','checked_at'))=2",
    )
    .bind(migration.checksum.as_ref())
    .bind(migration.description.as_ref())
    .execute(database)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;
    use sqlx::Connection;

    #[tokio::test]
    async fn old_branch_ledger_is_reconciled_without_losing_lyrics_checks() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = open_database(&path).await.unwrap();
        // Recreate the state from the unpublished branch: only its original
        // migration 54 was applied, and the main prefetch table did not exist.
        sqlx::raw_sql(
            "DROP TABLE prefetched_catalog_sources;
             DELETE FROM _sqlx_migrations WHERE version=54;
             UPDATE _sqlx_migrations SET version=54 WHERE version=55;
             INSERT INTO lyrics_checks(recording_id,provider,query,status,next_attempt_at,failures,last_error,checked_at)
             VALUES ('track','lrclib','{}','retry',100,2,'network',50);",
        )
        .execute(&mut database)
        .await
        .unwrap();
        database.close().await.unwrap();

        for _ in 0..2 {
            let mut database = open_database(&path).await.unwrap();
            let saved: (String, i64) = sqlx::query_as(
                "SELECT last_error, failures FROM lyrics_checks WHERE recording_id='track'",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(saved, ("network".into(), 2));
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM prefetched_catalog_sources")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(count, 0);
            let versions: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM _sqlx_migrations WHERE version IN (54,55) AND success=1",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_eq!(versions, 2);
            database.close().await.unwrap();
        }
    }

    #[tokio::test]
    async fn unrelated_checksum_is_not_rewritten() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = open_database(&path).await.unwrap();
        sqlx::raw_sql(
            "DELETE FROM _sqlx_migrations WHERE version=55;
             UPDATE _sqlx_migrations SET checksum=x'00' WHERE version=54;",
        )
        .execute(&mut database)
        .await
        .unwrap();
        reconcile_lyrics_version(&mut database).await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations WHERE version=55")
                .fetch_one(&mut database)
                .await
                .unwrap();
        assert_eq!(count, 0);
    }
}
