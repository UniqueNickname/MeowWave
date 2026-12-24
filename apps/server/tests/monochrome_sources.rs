use meowwave_server::sqlite_options;
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn upgrade_preserves_existing_provenance_and_accepts_only_opaque_monochrome_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = SqliteConnection::connect_with(&sqlite_options(&dir.path().join("test.sqlite")))
        .await
        .unwrap();
    let migrations = sqlx::migrate!();
    migrations.run_to(157, &mut db).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES ('track','Song','song','studio',0,1);
         INSERT INTO recording_sources VALUES ('prior','track','bandcamp','42:artist/song');
         INSERT INTO playback_source_observations VALUES ('prior',123);
         INSERT INTO storage_source_observations VALUES ('prior',1000,1,NULL);
         INSERT INTO audio_assets
         (id,recording_id,originating_source_id,sha256,size_bytes,container,codec,
          duration_ms,verification_state)
         VALUES ('asset','track','prior',lower(hex(zeroblob(32))),3,'mp3','mp3',1000,'verified');",
    )
    .execute(&mut db)
    .await
    .unwrap();
    migrations.run(&mut db).await.unwrap();
    sqlx::query("INSERT INTO recording_sources VALUES ('peer','track','monochrome',?)")
        .bind("x:Q9z1yW2eR3t4Y5u6I7o8pA9sD0fG1hJ2kL3zX8cV012")
        .execute(&mut db)
        .await
        .unwrap();
    for key in [
        "x:".to_owned() + &"a".repeat(42),
        "y:".to_owned() + &"a".repeat(43),
        "x:".to_owned() + &"a".repeat(44),
        "x:".to_owned() + &"a".repeat(42) + ".",
    ] {
        assert!(sqlx::query(
            "INSERT INTO recording_sources VALUES ('invalid','track','monochrome',?)"
        )
        .bind(key)
        .execute(&mut db)
        .await
        .is_err());
    }
    let preserved: (String, i64, i64) = sqlx::query_as(
        "SELECT originating_source_id,
         (SELECT count(*) FROM playback_source_observations WHERE source_id='prior'),
         (SELECT count(*) FROM storage_source_observations WHERE source_id='prior')
         FROM audio_assets WHERE id='asset'",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(preserved, ("prior".into(), 1, 1));
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&mut db)
        .await
        .unwrap()
        .is_empty());
}
