use super::fixtures::{add_job, add_user};
use crate::scheduler::{calendar, poll_snapshots_at, queue};

fn at(stamp: &str) -> i64 {
    stamp.parse::<jiff::Timestamp>().unwrap().as_millisecond()
}

#[tokio::test]
async fn preparation_waits_for_live_claim_and_restart_keeps_one_latest_job() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("preparation.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    sqlx::query("UPDATE schedule_config SET timezone='UTC',version=2")
        .execute(&db)
        .await
        .unwrap();
    add_user(&db, "alice").await;
    let now = at("2026-04-10T05:00:00Z");
    add_job(&db, "daily_mix", "alice", "2026-04-10").await;
    let first = queue::claim(&db, now).await.unwrap().unwrap();
    let before_expiry = now + 89_999;
    poll_snapshots_at(&db, now - 1, async |_| {}, || Ok(before_expiry), false)
        .await
        .unwrap();
    let prep: (String, i64) =
        sqlx::query_as("SELECT status,attempt FROM jobs WHERE kind='recommendation_prepare'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(prep, ("queued".into(), 0));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT fence FROM jobs WHERE id=?")
            .bind(&first.id)
            .fetch_one(&db)
            .await
            .unwrap(),
        first.fence
    );

    db.close().await;
    let db = crate::open_database(&path).await.unwrap();
    let after = now + 90_000;
    for _ in 0..2 {
        poll_snapshots_at(&db, now - 1, async |_| {}, || Ok(after), false)
            .await
            .unwrap();
    }
    let prep: (i64, String, String, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),slot,status,attempt,scheduled_at,enqueued_at,finished_at
         FROM jobs WHERE kind='recommendation_prepare'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        prep,
        (
            1,
            "2026-04-10".into(),
            "succeeded".into(),
            1,
            at("2026-04-10T04:50:00Z"),
            before_expiry,
            after
        )
    );
}

#[tokio::test]
async fn disable_and_change_one_calendar_without_reopening_published_slots() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("schedules.sqlite"))
        .await
        .unwrap();
    sqlx::query("UPDATE schedule_config SET timezone='UTC',version=2")
        .execute(&db)
        .await
        .unwrap();
    add_user(&db, "alice").await;
    let now = at("2026-05-22T05:31:00Z");
    crate::scheduler::recommendations::enqueue(&db, now, now - 1)
        .await
        .unwrap();
    let before: Vec<(String, String, String)> =
        sqlx::query_as("SELECT kind,slot,status FROM jobs WHERE scope='alice' ORDER BY kind")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(before.len(), 5);
    let old_recording = &before
        .iter()
        .find(|entry| entry.0 == "radio_recording")
        .unwrap()
        .1;
    sqlx::raw_sql(
        "UPDATE recommendation_schedules SET enabled=0 WHERE kind='radio_recording';
         UPDATE recommendation_schedules SET interval_days=1,local_time='03:30',timezone='UTC'
          WHERE kind='radio_artist';",
    )
    .execute(&db)
    .await
    .unwrap();
    crate::scheduler::recommendations::enqueue(&db, now, now - 1)
        .await
        .unwrap();
    let disabled: String =
        sqlx::query_scalar("SELECT status FROM jobs WHERE kind='radio_recording' AND slot=?")
            .bind(old_recording)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(disabled, "superseded");
    let mut conn = db.acquire().await.unwrap();
    assert_eq!(
        calendar::mechanism(&mut conn, "radio_artist", now)
            .await
            .unwrap()
            .slot
            .date,
        "2026-05-22"
    );
    assert_eq!(
        calendar::mechanism(&mut conn, "weekly_releases", now)
            .await
            .unwrap()
            .slot
            .starts,
        at("2026-05-22T05:05:00Z")
    );
}

#[tokio::test]
async fn long_outage_admits_only_one_slot_per_kind_in_bounded_profile_batches() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("backlog.sqlite"))
        .await
        .unwrap();
    for i in 0..100 {
        add_user(&db, &format!("user-{i:03}")).await;
    }
    let now = at("2026-05-22T05:31:00Z");
    crate::scheduler::recommendations::enqueue(&db, now, now)
        .await
        .unwrap();
    let counts: Vec<(i64, i64)> =
        sqlx::query_as("SELECT count(*),count(DISTINCT slot) FROM jobs GROUP BY kind")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(counts, vec![(64, 1); 5]);
}

#[tokio::test]
async fn automatic_recording_radio_does_not_remove_off_schedule_artist_stations() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("radio.sqlite"))
        .await
        .unwrap();
    let now = at("2026-05-22T05:31:00Z");
    super::fixtures::add_radio_seed_fixture(&db, "2026-05-22").await;
    sqlx::raw_sql(
        "UPDATE recommendation_schedules SET enabled=0 WHERE kind='radio_artist';
         INSERT INTO radio_stations
            (id,user_id,seed_kind,seed_id,config_version,created_at,updated_at,source)
         VALUES ('other-type','carol','artist','unrelated','previous',1,1,'daily');",
    )
    .execute(&db)
    .await
    .unwrap();
    for _ in 0..2 {
        poll_snapshots_at(&db, now - 1, async |_| {}, || Ok(now), false)
            .await
            .unwrap();
    }
    let statuses: Vec<(String, String)> =
        sqlx::query_as("SELECT kind,status FROM jobs WHERE kind IN ('radio_recording','radio_artist','radio_seeds') ORDER BY kind")
            .fetch_all(&db).await.unwrap();
    assert_eq!(
        statuses,
        vec![("radio_recording".into(), "succeeded".into())]
    );
    let content: Vec<(String, String)> =
        sqlx::query_as("SELECT slot,status FROM jobs WHERE kind='radio_snapshots' ORDER BY slot")
            .fetch_all(&db)
            .await
            .unwrap();
    assert!(!content.is_empty());
    assert!(content
        .iter()
        .all(|(slot, status)| slot.starts_with("auto/recording/") && status == "succeeded"));
    let artist: String =
        sqlx::query_scalar("SELECT id FROM radio_stations WHERE seed_kind='artist'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(artist, "other-type");
    let stations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM radio_stations WHERE seed_kind='recording'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(stations > 0);
}

#[tokio::test]
async fn edited_calendar_waits_for_next_window_through_dst() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("edited-schedule.sqlite"))
        .await
        .unwrap();
    add_user(&db, "alice").await;
    let changed = at("2026-03-07T10:00:00Z");
    sqlx::query(
        "UPDATE recommendation_schedules SET interval_days=1,local_time='02:30',
                 timezone='America/New_York',automatic_after=? WHERE kind='radio_artist'",
    )
    .bind(changed)
    .execute(&db)
    .await
    .unwrap();
    let occurs = at("2026-03-08T07:30:00Z");
    let jobs = || {
        sqlx::query_scalar::<_, String>("SELECT slot FROM jobs WHERE kind='radio_artist'")
            .fetch_all(&db)
    };
    for now in [changed, occurs - 1] {
        crate::scheduler::recommendations::enqueue(&db, now, changed)
            .await
            .unwrap();
        assert!(jobs().await.unwrap().is_empty());
    }
    crate::scheduler::recommendations::enqueue(&db, occurs, changed)
        .await
        .unwrap();
    assert_eq!(jobs().await.unwrap(), ["2026-03-08"]);
}
