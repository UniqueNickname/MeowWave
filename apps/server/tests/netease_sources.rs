use meowwave_server::sqlite_options;
use sqlx::{Connection, SqliteConnection};

#[tokio::test]
async fn netease_upgrade_keeps_sources_observations_and_samples_without_granting_downloads() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = SqliteConnection::connect_with(&sqlite_options(&dir.path().join("test.sqlite")))
        .await
        .unwrap();
    let migrations = sqlx::migrate!();
    migrations.run_to(121, &mut db).await.unwrap();
    sqlx::raw_sql("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
        VALUES ('track','Song','song','studio',0,1);
        INSERT INTO recording_sources VALUES ('prior','track','bandcamp','42:artist/song');
        INSERT INTO playback_source_observations VALUES ('prior',123);
        INSERT INTO storage_source_observations VALUES ('prior',1000,1,NULL);
        INSERT INTO storage_source_samples VALUES (lower(hex(zeroblob(18))),'bandcamp','success',20,123);")
        .execute(&mut db).await.unwrap();
    migrations.run(&mut db).await.unwrap();
    sqlx::raw_sql("INSERT INTO recording_sources VALUES ('nc','track','netease','3402808010');
        INSERT INTO storage_source_samples VALUES (lower(hex(zeroblob(18))),'netease','disabled',1,124);")
        .execute(&mut db).await.unwrap();
    for key in ["0", "0123", "123/456", "123?x=y", "-123"] {
        assert!(
            sqlx::query("INSERT INTO recording_sources VALUES ('invalid','track','netease',?)")
                .bind(key)
                .execute(&mut db)
                .await
                .is_err(),
            "{key}"
        );
    }
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM storage_source_samples),
        (SELECT count(*) FROM storage_authorized_audio),
        (SELECT count(*) FROM playback_source_observations WHERE source_id='prior'),
        (SELECT count(*) FROM storage_source_observations WHERE source_id='prior')",
    )
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(counts, (2, 0, 1, 1));
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&mut db)
        .await
        .unwrap()
        .is_empty());
}
