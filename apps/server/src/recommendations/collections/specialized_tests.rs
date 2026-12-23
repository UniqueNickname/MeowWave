use super::*;
use sqlx::Connection;

#[tokio::test]
async fn migration_registers_independent_schedules() {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!().run(&mut db).await.unwrap();
    let rows: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT kind, interval_days, local_time FROM recommendation_schedules
         WHERE kind IN ('discovery','forgotten') ORDER BY kind",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            ("discovery".into(), 3, "05:20".into()),
            ("forgotten".into(), 7, "05:25".into()),
        ]
    );
}

#[tokio::test]
async fn forgotten_respects_owner_redirects_recent_plays_and_immutable_runs() {
    let dir = tempfile::tempdir().unwrap();
    let pool = crate::open_database(&dir.path().join("fixture.sqlite"))
        .await
        .unwrap();
    let mut db = pool.acquire().await.unwrap();
    let now = 1_767_268_800_000_i64;
    let cutoff = now - 45 * pipeline::DAY_MS;
    sqlx::raw_sql(
        "INSERT INTO users VALUES ('u','U','u','fixture','user','active',1,0,0),
                                  ('v','V','v','fixture','user','active',1,0,0);
         INSERT INTO devices (id,user_id,name,platform,last_seen) VALUES
             ('du','u','Fixture','windows',0), ('dv','v','Fixture','windows',0);
         WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<12)
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             SELECT printf('%02d',i),printf('Track %02d',i),printf('%02d',i),'master',0,1 FROM n;
         UPDATE recordings SET merged_to='00' WHERE id='12';
         INSERT INTO recording_sources (id,recording_id,provider,external_key)
             SELECT id,id,'youtube','fixture00'||id FROM recordings;
         INSERT INTO likes SELECT 'u',id,1,1,1 FROM recordings WHERE id NOT IN ('00','11');
         INSERT INTO taste_recording_feedback VALUES ('u','09');",
    )
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playback_attempts
            (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
             duration_ms,unique_ms,union_ranges,context,terminal)
         SELECT 'du',id,'u',id,1, CASE WHEN id='08' THEN ?+1 ELSE ? END,
            60000,120000,60000,'[]','{}','finish'
         FROM recordings WHERE id NOT IN ('00','10','11')",
    )
    .bind(cutoff)
    .bind(cutoff)
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playback_attempts
            (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
             duration_ms,unique_ms,union_ranges,context,terminal)
         VALUES ('dv','01','v','01',1,?,60000,120000,60000,'[]','{}','finish'),
                ('du','skip','u','07',1,?,1000,120000,1000,'[]','{}','skip')",
    )
    .bind(now)
    .bind(now)
    .execute(&mut *db)
    .await
    .unwrap();
    let owner = ActiveAccount {
        user_id: "u".into(),
        device_id: "du".into(),
        role: "user".into(),
        desktop_authorized: false,
    };
    ensure_scheduled_runs(&mut db, &owner, CollectionKind::Forgotten, now, 1)
        .await
        .unwrap();
    let first: (String, i64) = sqlx::query_as(
        "SELECT id,generation_revision FROM recommendation_runs WHERE user_id='u' AND kind='forgotten'",
    ).fetch_one(&mut *db).await.unwrap();
    let tracks: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_run_items WHERE run_id=? ORDER BY recording_id",
    )
    .bind(&first.0)
    .fetch_all(&mut *db)
    .await
    .unwrap();
    assert_eq!(tracks, ["00", "01", "02", "03", "04", "05", "06", "07"]);
    ensure_scheduled_runs(&mut db, &owner, CollectionKind::Forgotten, now, 2)
        .await
        .unwrap();
    let still_visible: (String, i64) = sqlx::query_as(
        "SELECT id,generation_revision FROM recommendation_current_runs WHERE user_id='u' AND kind='forgotten'",
    ).fetch_one(&mut *db).await.unwrap();
    assert_eq!(
        first, still_visible,
        "insufficient evidence must keep the prior snapshot"
    );
}
