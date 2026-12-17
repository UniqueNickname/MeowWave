//! The unpublished lyrics branch originally used migration 54. Main now
//! owns that version; migrate the exact old ledger entry to 55 without
//! rerunning its ALTER TABLE statements or removing any profile data.
use sqlx::{Connection, SqliteConnection};

use super::MIGRATIONS;

pub(super) async fn reconcile(database: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    let ledger: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='_sqlx_migrations')",
    )
    .fetch_one(&mut *database)
    .await?;
    if !ledger {
        return Ok(());
    }
    reconcile_lyrics_version(database).await?;
    reconcile_discovery_index(database).await
}

async fn reconcile_lyrics_version(database: &mut SqliteConnection) -> Result<(), sqlx::Error> {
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

// Audit 21 was tested from an open PR. Accept only the exact published old
// checksum and repair the one known index with its ledger in one transaction.
const EARLY_DISCOVERY_CHECKSUM: &str =
    "e48171dea1ef8dc43e43f57d27be9d1f73651dfb6ddd39bf102560da23cc15628942421c8a0b2c781ddedb0e600d454c";

async fn reconcile_discovery_index(database: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    let Some(migration) = MIGRATIONS.iter().find(|migration| migration.version == 66) else {
        return Ok(());
    };
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let matched = sqlx::query(
        "UPDATE _sqlx_migrations SET checksum=?
           WHERE version=66 AND success=1 AND lower(hex(checksum))=? AND description=?
             AND EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='hint_discovery_identity'
                        AND tbl_name='discovery_source_hints'
                        AND sql='CREATE INDEX hint_discovery_identity' || char(10) ||
                          '    ON discovery_source_hints (json_extract(candidate_key, ''$[0]''))')",
    )
    .bind(migration.checksum.as_ref())
    .bind(EARLY_DISCOVERY_CHECKSUM)
    .bind(migration.description.as_ref())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if matched == 1 {
        sqlx::raw_sql(
            "DROP INDEX hint_discovery_identity;
             CREATE INDEX hint_discovery_identity
               ON discovery_source_hints (CASE WHEN json_valid(candidate_key) THEN json_extract(candidate_key, '$[0]') END);",
        )
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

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

    #[tokio::test]
    async fn early_discovery_index_is_upgraded_without_changing_hints() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = open_database(&path).await.unwrap();
        sqlx::raw_sql(
            "DROP INDEX hint_discovery_identity;
             CREATE INDEX hint_discovery_identity
    ON discovery_source_hints (json_extract(candidate_key, '$[0]'));
             INSERT INTO discovery_source_hints VALUES ('[\"123\"]', '{}', 10);",
        )
        .execute(&mut database)
        .await
        .unwrap();
        let bytes: Vec<_> = EARLY_DISCOVERY_CHECKSUM
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        sqlx::query("UPDATE _sqlx_migrations SET checksum=? WHERE version=66")
            .bind(bytes)
            .execute(&mut database)
            .await
            .unwrap();
        database.close().await.unwrap();

        let mut database = open_database(&path).await.unwrap();
        sqlx::query("INSERT INTO discovery_source_hints VALUES ('legacy-key', '{}', 20)")
            .execute(&mut database)
            .await
            .unwrap();
        let keys: Vec<String> = sqlx::query_scalar(
            "SELECT candidate_key FROM discovery_source_hints ORDER BY observed_at",
        )
        .fetch_all(&mut database)
        .await
        .unwrap();
        assert_eq!(keys, ["[\"123\"]", "legacy-key"]);
        database.close().await.unwrap();
        open_database(&path).await.unwrap().close().await.unwrap();
    }
}
