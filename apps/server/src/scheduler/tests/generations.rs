use crate::recommendations::current_slots;
use crate::scheduler::{clock, queue, recommendations};

use super::fixtures::{add_job, add_user};

#[tokio::test]
async fn manual_revision_preserves_original_items_and_fences_stale_workers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("generations.sqlite");
    let database = crate::open_database(&path).await.unwrap();
    add_user(&database, "alice").await;
    add_user(&database, "bob").await;
    let now = clock().unwrap();
    let mut read = database.acquire().await.unwrap();
    let slot = current_slots(&mut read, now).await.unwrap().weekly;
    drop(read);
    sqlx::query(
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision)
         VALUES ('record','Record','record','master',0,1);
         ",
    )
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO release_groups(id,title,sort_key,type,first_date,date_precision,created_at)
         VALUES ('group','Album','album','album',?,'day',0)",
    )
    .bind(&slot)
    .execute(&database)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO releases(id,group_id,title,release_date,date_precision,revision)
         SELECT 'release',id,'Album',first_date,'day',1 FROM release_groups WHERE id='group';
         INSERT INTO release_tracks(release_id,disc,position,recording_id) VALUES ('release',1,1,'record');",
    )
    .execute(&database)
    .await
    .unwrap();
    add_job(&database, "weekly_releases", "alice", &slot).await;
    let first = queue::claim(&database, clock().unwrap())
        .await
        .unwrap()
        .unwrap();
    recommendations::process(&database, &first).await.unwrap();
    let original: (String, String) = sqlx::query_as(
        "SELECT r.id, i.recording_id FROM recommendation_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         WHERE r.user_id='alice' AND r.generation_revision=1",
    )
    .fetch_one(&database)
    .await
    .unwrap();

    sqlx::query("UPDATE jobs SET status='queued',generation_revision=2,fence=fence+1,next_attempt_at=0 WHERE id=?")
        .bind(&first.id).execute(&database).await.unwrap();
    let second = queue::claim(&database, clock().unwrap())
        .await
        .unwrap()
        .unwrap();
    recommendations::process(&database, &first).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_runs")
            .fetch_one(&database)
            .await
            .unwrap(),
        1
    );
    sqlx::raw_sql(
        "CREATE TRIGGER fail_second_item BEFORE INSERT ON recommendation_run_items
         WHEN EXISTS(SELECT 1 FROM recommendation_runs r WHERE r.id=NEW.run_id AND r.generation_revision=2)
         BEGIN SELECT RAISE(ABORT, 'synthetic failure'); END;",
    ).execute(&database).await.unwrap();
    assert!(recommendations::process(&database, &second).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recommendation_runs")
            .fetch_one(&database)
            .await
            .unwrap(),
        1
    );
    sqlx::query("DROP TRIGGER fail_second_item")
        .execute(&database)
        .await
        .unwrap();
    recommendations::process(&database, &second).await.unwrap();
    recommendations::process(&database, &second).await.unwrap();

    database.close().await;
    let restarted = crate::open_database(&path).await.unwrap();
    let rows: Vec<(String, i64, String, String)> = sqlx::query_as(
        "SELECT r.id, r.generation_revision, i.recording_id, r.slot
         FROM recommendation_runs r JOIN recommendation_run_items i ON i.run_id=r.id
         WHERE r.user_id='alice' ORDER BY r.generation_revision",
    )
    .fetch_all(&restarted)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0],
        (original.0.clone(), 1, original.1.clone(), slot.clone())
    );
    assert_eq!(
        (rows[1].1, rows[1].2.as_str(), rows[1].3.as_str()),
        (2, "record", slot.as_str())
    );
    assert_ne!(rows[1].0, original.0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM recommendation_runs WHERE user_id='bob'"
        )
        .fetch_one(&restarted)
        .await
        .unwrap(),
        0
    );
}

#[tokio::test]
async fn manual_mix_publishes_once_despite_concurrent_catalog_writes() {
    standard_generation(false, false).await;
}

#[tokio::test]
async fn manual_mix_does_not_publish_after_cancellation_during_calculation() {
    standard_generation(true, false).await;
}

#[tokio::test]
async fn manual_mix_rejects_newly_excluded_selected_artist() {
    standard_generation(false, true).await;
}

async fn standard_generation(cancel: bool, exclude: bool) {
    let temp = tempfile::tempdir().unwrap();
    let db = crate::open_database(&temp.path().join("manual-race.sqlite"))
        .await
        .unwrap();
    let now = clock().unwrap();
    add_user(&db, "alice").await;
    sqlx::raw_sql(
        "INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision)
         VALUES ('track','Fixture track','fixture track',180000,'master',0,1);
         INSERT INTO artists(id,name,sort_key,created_at) VALUES ('artist','Fixture artist','fixture artist',0);
         INSERT INTO recording_credits(recording_id,position,artist_id,role)
         VALUES ('track',1,'artist','credited');
         INSERT INTO likes (user_id,entity_id,active,version,changed_at)
         VALUES ('alice','track',1,1,0);",
    )
    .execute(&db)
    .await
    .unwrap();
    let slot = {
        let mut conn = db.acquire().await.unwrap();
        current_slots(&mut conn, now).await.unwrap().daily
    };
    add_job(&db, "daily_mix", "alice", &slot).await;
    sqlx::query("UPDATE jobs SET manual_priority=1,generation_revision=2,next_attempt_at=0 WHERE kind='daily_mix'")
        .execute(&db).await.unwrap();
    let job = queue::claim(&db, now).await.unwrap().unwrap();
    let writer = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with((*db.connect_options()).clone())
        .await
        .unwrap();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let result = recommendations::process_collection_at(&db, &job, &|| Ok(now), async || {
        calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // A separate connection updates data on every read attempt. Retrying
        // the deferred writer would hit SQLITE_BUSY_SNAPSHOT every time.
        sqlx::query("UPDATE recordings SET revision=revision+1 WHERE id='track'")
            .execute(&writer)
            .await
            .unwrap();
        if exclude {
            sqlx::query("INSERT INTO disliked_artists VALUES ('alice','artist')")
                .execute(&writer)
                .await
                .unwrap();
        }
        if cancel {
            sqlx::query("UPDATE jobs SET cancellation_requested_at=? WHERE id=?")
                .bind(now)
                .bind(&job.id)
                .execute(&writer)
                .await
                .unwrap();
        }
    })
    .await;
    if exclude {
        assert!(matches!(
            result,
            Err(crate::auth::AuthFailure::SyncConflict)
        ));
    } else {
        result.unwrap();
    }
    assert_eq!(
        calls.into_inner(),
        1,
        "the read phase must not be repeated after a concurrent writer"
    );
    if cancel {
        assert!(queue::finish_cancellation(&db, &job, now).await.unwrap());
        let result = super::fixtures::job_status(&db, "daily_mix").await;
        assert_eq!(result, ("superseded".into(), Some("JOB_CANCELLED".into())));
    } else if !exclude {
        assert_eq!(
            super::fixtures::job_status(&db, "daily_mix").await,
            ("succeeded".into(), None)
        );
    }
    let revisions: Vec<i64> = sqlx::query_scalar(
        "SELECT generation_revision FROM recommendation_runs WHERE user_id='alice' AND kind='daily_mix'",
    ).fetch_all(&db).await.unwrap();
    assert_eq!(revisions, if cancel || exclude { vec![] } else { vec![2] });
}

#[tokio::test]
async fn thematic_history_explains_no_publication_for_empty_library() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("themes.sqlite"))
        .await
        .unwrap();
    add_user(&database, "alice").await;
    let mut connection = database.acquire().await.unwrap();
    let slot = current_slots(&mut connection, clock().unwrap())
        .await
        .unwrap()
        .thematic;
    drop(connection);
    add_job(&database, "thematic", "alice", &slot).await;
    sqlx::query("UPDATE jobs SET manual_priority=1 WHERE scope='alice'")
        .execute(&database)
        .await
        .unwrap();
    let job = queue::claim(&database, clock().unwrap())
        .await
        .unwrap()
        .unwrap();
    recommendations::process(&database, &job).await.unwrap();
    let (outcome, raw): (String, String) = sqlx::query_as(
        "SELECT outcome,theme_summary FROM recommendation_job_history WHERE owner='alice'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(outcome, "failed");
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["published"], 0);
    assert!(json["evaluated"].as_u64().unwrap() > 0);
    assert_eq!(json["evaluated"], json["insufficient_evidence"]);
}
