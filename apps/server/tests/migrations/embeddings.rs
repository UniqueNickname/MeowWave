use super::*;

#[tokio::test]
async fn embedding_registry_migration_enforces_versioned_vector_cache() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(37, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('track','Track','track','original',0,1);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES
            ('model-1','fixture/model','v1',4,'{\"sample_rate\":48000}',
             '0000000000000000000000000000000000000000000000000000000000000001',
             'allowed','test-license',0,0),
            ('model-2','fixture/model','v2',4,'{\"sample_rate\":48000}',
             '0000000000000000000000000000000000000000000000000000000000000002',
             'candidate','test-license',0,0);",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES
            ('track','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000003',
             'worker:analysis-1',0);",
    )
    .execute(&database)
    .await
    .unwrap();

    let duplicate = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000004',
             'worker:analysis-2',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(duplicate
        .to_string()
        .contains("UNIQUE constraint failed: embeddings.recording_id"));

    let oversized_model = sqlx::query(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES ('model-big','fixture/big','v1',2049,'{}',
             '0000000000000000000000000000000000000000000000000000000000000005',
             'candidate','test-license',0,0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(oversized_model
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let oversized_vector = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',2049,?,
             '0000000000000000000000000000000000000000000000000000000000000006',
             'worker:analysis-3',0)",
    )
    .bind(vec![0_u8; 2049 * 4])
    .execute(&database)
    .await
    .unwrap_err();
    assert!(oversized_vector
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let short_vector = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',4,x'0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000007',
             'worker:analysis-4',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(short_vector
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let empty_provenance = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-2','v2',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000008','','0')",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(empty_provenance
        .as_database_error()
        .unwrap()
        .to_string()
        .contains("CHECK constraint failed"));

    let wrong_version = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-1','v9',4,x'0000803f0000803f0000803f0000803f',
             '0000000000000000000000000000000000000000000000000000000000000009',
             'worker:analysis-5',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(wrong_version
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    let unknown_model = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-absent','v1',4,x'0000803f0000803f0000803f0000803f',
             '000000000000000000000000000000000000000000000000000000000000000a',
             'worker:analysis-6',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(unknown_model
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    let unknown_recording = sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track-absent','model-1','v1',4,x'0000803f0000803f0000803f0000803f',
             '000000000000000000000000000000000000000000000000000000000000000b',
             'worker:analysis-7',0)",
    )
    .execute(&database)
    .await
    .unwrap_err();
    assert!(unknown_recording
        .as_database_error()
        .unwrap()
        .is_foreign_key_violation());

    // Граница 2048 допустима: модель и вектор из 2048 float32 (8192 байта).
    sqlx::query(
        "INSERT INTO embedding_models
            (id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
         VALUES ('model-edge','fixture/edge','v1',2048,'{}',
             '000000000000000000000000000000000000000000000000000000000000000c',
             'candidate','test-license',0,0)",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO embeddings
            (recording_id,model_id,version,dim,vector,checksum,provenance,created_at)
         VALUES ('track','model-edge','v1',2048,?,
             '000000000000000000000000000000000000000000000000000000000000000d',
             'worker:analysis-8',0)",
    )
    .bind(vec![0_u8; 2048 * 4])
    .execute(&database)
    .await
    .unwrap();
    database.close().await;

    for _ in 0..2 {
        let current = open_database(&path).await.unwrap();
        let vectors: i64 = sqlx::query_scalar("SELECT count(*) FROM embeddings")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(vectors, 2);
        let models: i64 = sqlx::query_scalar("SELECT count(*) FROM embedding_models")
            .fetch_one(&current)
            .await
            .unwrap();
        assert_eq!(models, 3);
        assert!(sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&current)
            .await
            .unwrap()
            .is_empty());
        current.close().await;
    }
}
