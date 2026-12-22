use super::*;

#[tokio::test]
async fn daily_cache_migrates_old_jobs_and_resumes_unfinished_aliases() {
    let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql("CREATE TABLE users(id TEXT PRIMARY KEY); INSERT INTO users VALUES('owner');")
        .execute(&db)
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../../../../migrations/0146_yandex_import_artist_cache.sql"
    ))
    .execute(&db)
    .await
    .unwrap();
    let now = crate::auth::now_ms().unwrap();
    let mut complete = cache::Index::new("artist".into(), vec![], false);
    complete.aliases.push("alias".into());
    let mut unfinished = cache::Index::new("second".into(), vec![], false);
    unfinished.albums.push(cache::ReleaseRef {
        id: "mc-a-55".into(),
        root: "mc-b-10".into(),
        title: "Release".into(),
        kind: Some("album".into()),
        fingerprint: None,
        track_count: None,
        verified: false,
    });
    let mut newer_unfinished = unfinished.clone();
    newer_unfinished.aliases = complete.aliases.clone();
    for (job, index, time) in [
        ("job1", &complete, now - 1000),
        ("job2", &complete, now),
        ("job3", &unfinished, now),
        ("newer", &newer_unfinished, now + 1),
    ] {
        let mut legacy = serde_json::to_value(index).unwrap();
        legacy.as_object_mut().unwrap().remove("release_tracks");
        legacy.as_object_mut().unwrap().remove("baseline");
        for release in legacy["albums"].as_array_mut().unwrap() {
            let fields = release.as_object_mut().unwrap();
            for field in ["verified", "track_count", "fingerprint"] {
                fields.remove(field);
            }
        }
        sqlx::query("INSERT INTO yandex_import_artist_cache VALUES('owner',?,?,'policy',?,?)")
            .bind(job)
            .bind(&index.aliases[0])
            .bind(legacy.to_string())
            .bind(time)
            .execute(&db)
            .await
            .unwrap();
    }
    sqlx::raw_sql(include_str!(
        "../../../../../migrations/0147_yandex_import_daily_cache.sql"
    ))
    .execute(&db)
    .await
    .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM yandex_import_artist_cache")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        count, 2,
        "duplicate checkpoints must collapse to one shared artist"
    );
    let (key, cached, _) = cache::load(&db, "owner", "alias", "policy")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(key, "artist");
    assert!(cached.done());
    let completed: i64 = sqlx::query_scalar(
        "SELECT completed_at FROM yandex_import_artist_cache WHERE artist_key='artist'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(completed, now);
    let (_, checkpoint, _) = cache::load(&db, "owner", "second", "policy")
        .await
        .unwrap()
        .unwrap();
    assert!(!checkpoint.done());
    assert_eq!(checkpoint.albums[0].id, "mc-a-55");
    assert!(cache::load(&db, "owner", "alias", "new-policy")
        .await
        .unwrap()
        .is_none());
}
