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
