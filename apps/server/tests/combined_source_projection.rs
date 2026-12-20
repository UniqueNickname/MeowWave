use meowwave_server::sqlite_options;
use sqlx::{Connection, SqliteConnection};
use std::borrow::Cow;

#[tokio::test]
async fn combined_catalog_preserves_both_sources_after_either_branch() {
    let full = sqlx::migrate!();
    for skipped in [[126, 127], [128, 129]] {
        let directory = tempfile::tempdir().unwrap();
        let mut db = SqliteConnection::connect_with(&sqlite_options(
            &directory.path().join("meowwave.sqlite"),
        ))
        .await
        .unwrap();
        let previous = sqlx::migrate::Migrator {
            migrations: Cow::Owned(
                full.iter()
                    .filter(|migration| {
                        migration.version < 130 && !skipped.contains(&migration.version)
                    })
                    .cloned()
                    .collect(),
            ),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        previous.run_direct(&mut db).await.unwrap();
        let (provider, existing_id) = if skipped[0] == 126 {
            ("monochrome", "mc-t-89")
        } else {
            ("khinsider", "kh-t-score/test.mp3")
        };
        sqlx::query(
            "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
             VALUES ('existing', 'Existing', 'existing', 'studio', 0, 1)",
        )
        .execute(&mut db)
        .await
        .unwrap();
        add_evidence(&mut db, "existing", provider, existing_id).await;
        full.run_direct(&mut db).await.unwrap();
        sqlx::query(
            "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
             VALUES ('other', 'Other', 'other', 'studio', 0, 1)",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let (other_provider, other_id) = if provider == "monochrome" {
            ("khinsider", "kh-t-score/test.mp3")
        } else {
            ("monochrome", "mc-t-89")
        };
        add_evidence(&mut db, "other", other_provider, other_id).await;
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT json_extract(metadata, '$.discovery_id') FROM catalog_track_metadata
             WHERE recording_id IN ('existing', 'other') ORDER BY recording_id",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(ids, [existing_id, other_id]);
    }
}

async fn add_evidence(db: &mut SqliteConnection, row: &str, source: &str, id: &str) {
    sqlx::query(
        "INSERT INTO metadata_evidence
         (id, kind, entity_id, field, value, origin, confidence, observed_at)
         VALUES (?, 'recording', ?, 'metadata', json_object('discovery_id', ?), ?, 1, 0)",
    )
    .bind(row)
    .bind(row)
    .bind(id)
    .bind(source)
    .execute(db)
    .await
    .unwrap();
}
