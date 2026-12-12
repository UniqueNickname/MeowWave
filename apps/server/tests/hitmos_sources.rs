use meowwave_server::{open_database, sqlite_options};
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn provider_upgrade_preserves_audio_asset_and_storage_link() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("meowwave.sqlite");
    let mut previous = SqliteConnection::connect_with(&sqlite_options(&path))
        .await
        .unwrap();
    sqlx::migrate!().run_to(58, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
         VALUES ('track', 'Track', 'track', 'studio', 0, 1);
         INSERT INTO recording_sources VALUES ('source', 'track', 'soundcloud', '123');
         INSERT INTO storage_nodes (id, credential_hash, endpoint, generation)
         VALUES ('node', zeroblob(32), 'https://storage.example', 1);
         INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES ('node', lower(hex(zeroblob(32))), 3, 1, 'ready', 1);
         INSERT INTO audio_assets
         (id, recording_id, originating_source_id, sha256, size_bytes, container, codec,
          bitrate, sample_rate, duration_ms, verification_state)
         VALUES ('asset', 'track', 'source', lower(hex(zeroblob(32))), 3, 'mp3', 'mp3',
                 128000, 44100, 1000, 'verified');
         INSERT INTO storage_audio_objects VALUES ('asset', 'node', lower(hex(zeroblob(32))));
         INSERT INTO storage_asset_permissions VALUES ('asset', 'audio', 'Synthetic fixture', 0);",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    sqlx::migrate!().run_to(67, &mut previous).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recording_sources VALUES ('retired', 'track', 'hitmoz', '456');
         INSERT INTO storage_source_observations VALUES ('retired', 1000, 1, NULL);
         INSERT INTO storage_source_observations VALUES ('source', 1000, 1, NULL);
         INSERT INTO audio_assets
         (id, recording_id, originating_source_id, sha256, size_bytes, container, codec,
          duration_ms, verification_state)
         VALUES ('retired-asset', 'track', 'retired', lower(hex(randomblob(32))), 3,
                 'mp3', 'mp3', 1000, 'verified');
         INSERT INTO storage_audio_objects
         VALUES ('retired-asset', 'node', lower(hex(zeroblob(32))));",
    )
    .execute(&mut previous)
    .await
    .unwrap();
    previous.close().await.unwrap();

    let database = open_database(&path).await.unwrap();
    let existing: (String, String, String) = sqlx::query_as(
        "SELECT a.originating_source_id, l.node_id, p.provenance
         FROM audio_assets a JOIN storage_audio_objects l ON l.asset_id = a.id
         JOIN storage_asset_permissions p ON p.asset_id = a.id
         WHERE a.id = 'asset'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(
        existing,
        ("source".into(), "node".into(), "Synthetic fixture".into())
    );
    sqlx::query("INSERT INTO recording_sources VALUES ('hitmos_fm', 'track', 'hitmos_fm', '123')")
        .execute(&database)
        .await
        .unwrap();
    assert!(sqlx::query(
        "INSERT INTO recording_sources VALUES ('invalid', 'track', 'hitmos_fm', '../123')"
    )
    .execute(&database)
    .await
    .is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recording_sources")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(count, 2);
    let observations: Vec<String> =
        sqlx::query_scalar("SELECT source_id FROM storage_source_observations")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(observations, vec!["source".to_owned()]);
    let retired_asset: (Option<String>, String) = sqlx::query_as(
        "SELECT a.originating_source_id, l.node_id
         FROM audio_assets a JOIN storage_audio_objects l ON l.asset_id = a.id
         WHERE a.id = 'retired-asset'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(retired_asset, (None, "node".into()));
    assert!(sqlx::query(
        "INSERT INTO recording_sources VALUES ('retired', 'track', 'hitmoz', '123')"
    )
    .execute(&database)
    .await
    .is_err());
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&database)
        .await
        .unwrap()
        .is_empty());
}
