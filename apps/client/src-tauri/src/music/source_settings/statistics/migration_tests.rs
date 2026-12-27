use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn migration_keeps_imports_and_verified_origins_separate_from_legacy_matches() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        r#"CREATE TABLE managed_audio(recording_id TEXT, duration_ms INTEGER, size_bytes INTEGER, catalog_payload TEXT, provenance TEXT);
           CREATE TABLE provider_observations(recording_id TEXT, provider TEXT, observed_duration_ms INTEGER, download_error TEXT, payload TEXT);
           CREATE TABLE verified_catalog_sources(recording_id TEXT, provider TEXT, duration_ms INTEGER);
           CREATE TABLE outbox(kind TEXT, entity_id TEXT, payload TEXT, state TEXT, local_seq INTEGER);
           INSERT INTO managed_audio VALUES
             ('single',90000,3,NULL,NULL), ('conflict',90000,4,NULL,NULL), ('receipt',90000,5,NULL,NULL),
             ('file',90000,6,'{}',NULL), ('known',90000,7,NULL,'{"origin":{"provider":"youtube"}}'),
             ('failed',90000,8,NULL,NULL), ('mismatch',90000,9,NULL,NULL),
             ('last-usable',90000,11,NULL,NULL),
             ('typed-import',90000,10,NULL,'{"downloaded_via":"local_import"}');
           INSERT INTO provider_observations VALUES
             ('single','soundcloud',89500,NULL,'{}'), ('conflict','youtube',90000,NULL,'{}'),
             ('conflict','soundcloud',90000,NULL,'{}'), ('receipt','hitmos_fm',90000,NULL,'{}'),
             ('file','youtube',90000,NULL,'{}'), ('known','soundcloud',90000,NULL,'{}'),
             ('failed','youtube',90000,'PROVIDER_TIMEOUT','{}'), ('mismatch','soundcloud',95000,NULL,'{}'),
             ('typed-import','youtube',90000,NULL,'{}');
           INSERT INTO verified_catalog_sources VALUES ('last-usable','hitmos_fm',89800);
           INSERT INTO outbox VALUES
             ('availability','00000000-0000-0000-0000-000000000000/receipt',
              '{"state":"available","download":{"provider":"youtube","duration_ms":90000}}','pending',1);"#,
    ).execute(&mut db).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../migrations/0069_legacy_local_audio_source.sql"
    ))
    .execute(&mut db)
    .await
    .unwrap();
    let guessed: Vec<(String,String)> = sqlx::query_as(
        "SELECT recording_id,legacy_source_provider FROM managed_audio WHERE legacy_source_provider IS NOT NULL ORDER BY recording_id",
    ).fetch_all(&mut db).await.unwrap();
    assert_eq!(
        guessed,
        vec![
            ("last-usable".into(), "hitmos_fm".into()),
            ("receipt".into(), "youtube".into()),
            ("single".into(), "soundcloud".into())
        ]
    );
    sqlx::raw_sql(
        "ALTER TABLE managed_audio ADD COLUMN sha256 BLOB;
         ALTER TABLE managed_audio ADD COLUMN saved_at INTEGER;
         UPDATE managed_audio SET sha256=randomblob(32), saved_at=rowid;",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let rows = super::inventory(&mut db).await.unwrap();
    assert!(rows
        .iter()
        .any(|r| r.origin == "import" && r.files == 2 && r.bytes == 16));
    assert!(rows
        .iter()
        .any(|r| r.origin == "youtube" && r.files == 2 && r.bytes == 12));
    assert!(rows
        .iter()
        .any(|r| r.origin == "unknown" && r.files == 3 && r.bytes == 21));
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM managed_audio WHERE provenance IS NOT NULL"
        )
        .fetch_one(&mut db)
        .await
        .unwrap(),
        2
    );
}
