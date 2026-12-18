// Снимки рекомендаций и семян радио: актуальные слоты публикуются, устаревшие
// закрываются как superseded, карусели daily-станций строятся из истории.

use crate::config::ServerConfig;
use crate::recommendations::current_slots;
use crate::scheduler::{clock, poll};

use super::fixtures::{add_job, add_radio_seed_fixture, add_user, daily_seed_rows, job_status};

// A poll deliberately handles at most four snapshot jobs. Fixture insertion
// adds another user and a stale job can consume a slot; drain all due work
// without relying on random UUID tie-breaking or increasing production limits.
async fn drain(database: &sqlx::SqlitePool, config: &ServerConfig) {
    for _ in 0..8 {
        poll(database, config).await.unwrap();
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE kind IN
             ('daily_mix','weekly_releases','thematic','radio_seeds','radio_recording','radio_artist')
             AND status IN ('queued','retry') AND next_attempt_at <= ?)",
        )
        .bind(clock().unwrap())
        .fetch_one(database)
        .await
        .unwrap();
        if !pending {
            return;
        }
    }
    panic!("due recommendation jobs did not drain");
}

#[tokio::test]
async fn poll_publishes_current_slots_and_supersedes_stale_ones() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite")).await;
    let database = database.unwrap();
    add_user(&database, "alice").await;
    let now = clock().unwrap();
    let slots = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap()
    };
    add_job(&database, "weekly_releases", "alice", &slots.weekly).await;
    add_job(&database, "thematic", "alice", "2000-01-01").await;
    add_job(&database, "taste_refresh", "alice", "current").await;
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;

    assert_eq!(job_status(&database, "daily_mix").await.0, "succeeded");
    assert_eq!(
        job_status(&database, "weekly_releases").await.0,
        "succeeded"
    );
    let thematic: Vec<(String, String)> =
        sqlx::query_as("SELECT slot, status FROM jobs WHERE kind = 'thematic' ORDER BY slot")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(
        thematic,
        [
            ("2000-01-01".to_owned(), "superseded".to_owned()),
            (slots.thematic.clone(), "succeeded".to_owned()),
        ]
    );
    assert_eq!(job_status(&database, "taste_refresh").await.0, "queued");

    // Снимки текущего слота опубликованы, устаревший слот — нет.
    let runs: Vec<(String, String)> = sqlx::query_as(
        "SELECT kind, slot FROM recommendation_runs WHERE user_id = 'alice' ORDER BY kind",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(
        runs,
        [
            ("daily_mix".to_owned(), slots.daily.clone()),
            ("weekly_releases".to_owned(), slots.weekly.clone()),
        ]
    );
}

#[tokio::test]
async fn empty_snapshots_are_not_republished_in_the_same_slot() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_user(&database, "alice").await;
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;

    let now = clock().unwrap();
    sqlx::raw_sql(
        "UPDATE recommendation_runs SET published_at=0;
         UPDATE jobs SET scheduled_at=0 WHERE kind IN ('daily_mix','weekly_releases');",
    )
    .execute(&database)
    .await
    .unwrap();
    crate::scheduler::recommendations::enqueue(&database, now, now)
        .await
        .unwrap();
    assert_eq!(job_status(&database, "daily_mix").await.0, "succeeded");
    assert_eq!(
        job_status(&database, "weekly_releases").await.0,
        "succeeded"
    );
    drain(&database, &config).await;
    let timestamps: Vec<i64> = sqlx::query_scalar(
        "SELECT published_at FROM recommendation_runs WHERE user_id='alice' ORDER BY kind",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(timestamps, [0, 0]);
}

#[tokio::test]
async fn catchup_respects_24_hours_and_independent_live_slots() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_user(&database, "alice").await;
    let now = jiff::Timestamp::from_millisecond(1_800_000_000_000)
        .unwrap()
        .as_millisecond();
    let slots = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap()
    };
    let boundary = slots.daily_started_at;
    let previous = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, boundary - 1).await.unwrap()
    };
    for kind in ["daily_mix", "weekly_releases"] {
        sqlx::query(
            "INSERT INTO recommendation_runs
             (id,user_id,kind,slot,config_version,state,published_at)
             VALUES (?1,'alice',?1,?2,'fixture','partial',?3)",
        )
        .bind(kind)
        .bind(&previous.daily)
        .bind(boundary - 86_400_000)
        .execute(&database)
        .await
        .unwrap();
    }
    let count = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM jobs WHERE kind IN ('daily_mix','weekly_releases')",
        )
        .fetch_one(&database)
        .await
        .unwrap()
    };
    // Restart exactly 24h after publication: not overdue yet.
    crate::scheduler::recommendations::enqueue(&database, boundary, boundary)
        .await
        .unwrap();
    assert_eq!(count().await, 0);
    // Only the daily slot has rolled over so far.
    crate::scheduler::recommendations::enqueue(&database, boundary + 1, boundary + 1)
        .await
        .unwrap();
    assert_eq!(count().await, 1);
    crate::scheduler::recommendations::enqueue(&database, boundary + 300_000, boundary + 300_000)
        .await
        .unwrap();
    assert_eq!(count().await, 2);
    sqlx::query("DELETE FROM jobs")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("UPDATE recommendation_runs SET published_at=?")
        .bind(boundary - 3_600_000)
        .execute(&database)
        .await
        .unwrap();
    // The live worker advances at each independent local slot.
    for (now, count_expected) in [
        (boundary, 1),
        (boundary + 299_999, 1),
        (boundary + 300_000, 2),
    ] {
        crate::scheduler::recommendations::enqueue(&database, now, boundary - 1)
            .await
            .unwrap();
        assert_eq!(count().await, count_expected);
    }
}

#[tokio::test]
async fn weekly_slot_migration_never_republishes_a_slot_already_served_at_five() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("weekly-migration.sqlite"))
        .await
        .unwrap();
    add_user(&db, "alice").await;
    sqlx::query("UPDATE schedule_config SET timezone='UTC'")
        .execute(&db)
        .await
        .unwrap();
    let now = "2026-12-18T05:05:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    sqlx::query(
        "INSERT INTO recommendation_runs (id,user_id,kind,slot,config_version,state,published_at)
        VALUES ('old','alice','weekly_releases','2026-12-18','old-policy','partial',?)",
    )
    .bind(now - 300_000)
    .execute(&db)
    .await
    .unwrap();
    for checked in [now - 1, now] {
        crate::scheduler::recommendations::enqueue(&db, checked, now - 300_001)
            .await
            .unwrap();
    }
    let job_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind='weekly_releases'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(job_count, 0);
    let previous: String = sqlx::query_scalar(
        "SELECT id FROM recommendation_current_runs WHERE kind='weekly_releases'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(previous, "old");
}

#[tokio::test]
async fn poll_keeps_weekly_snapshot_after_catalog_import_and_cleans_expired_streams() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_user(&database, "alice").await;
    let now = clock().unwrap();
    let day = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap().weekly
    };
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;

    add_radio_seed_fixture(&database, &day).await;
    sqlx::query(
        "INSERT INTO recommendation_streams
         (id, user_id, device_id, kind, config_version, revision, issued, last_activity_at, expires_at)
         VALUES ('expired', 'carol', 'dev-carol', 'wave', 'v1', 1, '[]', 0, 0),
                ('live', 'carol', 'dev-carol', 'wave', 'v1', 1, '[]', ?1, ?1 + 10000000)",
    )
    .bind(now)
    .execute(&database)
    .await
    .unwrap();

    // The full poll remains idempotent inside the hour. Advance cleanup independently.
    crate::scheduler::maintenance::poll(&database, now + 3_600_000)
        .await
        .unwrap();
    drain(&database, &config).await;
    let items: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_run_items i JOIN recommendation_runs r ON r.id = i.run_id
         WHERE r.user_id = 'alice' AND r.kind = 'weekly_releases' AND r.slot = ?",
    )
    .bind(&day)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(items, 0);
    let streams: Vec<String> = sqlx::query_scalar("SELECT id FROM recommendation_streams")
        .fetch_all(&database)
        .await
        .unwrap();
    assert_eq!(streams, ["live"]);
}

#[tokio::test]
async fn radio_seeds_materializes_daily_station_carousels() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    let now = clock().unwrap();
    let day = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap().daily
    };
    add_radio_seed_fixture(&database, &day).await;
    // Станция, запущенная пользователем, остаётся независимо от семян;
    // устаревшая daily-станция (rec-4 без истории) будет удалена.
    sqlx::raw_sql(sqlx::AssertSqlSafe(
        "INSERT INTO radio_stations (id, user_id, seed_kind, seed_id, config_version, created_at, updated_at, source)
             VALUES ('st-user', 'carol', 'recording', 'rec-2', 'recommendations-v1', 1, 1, 'user'),
                    ('st-stale', 'carol', 'recording', 'rec-4', 'recommendations-v1', 1, 1, 'daily');",
    ))
    .execute(&database)
    .await
    .unwrap();
    let slots = {
        let mut connection = database.acquire().await.unwrap();
        current_slots(&mut connection, now).await.unwrap()
    };
    add_job(&database, "radio_seeds", "carol", &slots.daily).await;
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;

    assert_eq!(job_status(&database, "radio_seeds").await.0, "succeeded");
    // Не более одного семени-записи на ведущего исполнителя: rec-2 уступает
    // rec-1; исполнитель представлен art-1 и art-2.
    assert_eq!(
        daily_seed_rows(&database).await,
        [
            ("artist".to_owned(), "art-1".to_owned()),
            ("artist".to_owned(), "art-2".to_owned()),
            ("recording".to_owned(), "rec-1".to_owned()),
            ("recording".to_owned(), "rec-3".to_owned()),
        ]
    );
    let user_station: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM radio_stations WHERE id = 'st-user' AND source = 'user'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(user_station, 1);
    let stale_left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM radio_stations WHERE id = 'st-stale'")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!(stale_left, 0);

    // Карусели построены: у записи-семени семя открывает карусель.
    let built: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' AND carousel_updated_at IS NOT NULL",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(built, 4);
    let items: Vec<(i64, String)> = sqlx::query_as(
        "SELECT position, recording_id FROM radio_station_items
             WHERE station_id = (SELECT id FROM radio_stations
                                 WHERE user_id = 'carol' AND source = 'daily'
                                   AND seed_kind = 'recording' AND seed_id = 'rec-1')
             ORDER BY position",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert!(!items.is_empty());
    assert_eq!(items[0], (0, "rec-1".to_owned()));
    assert_eq!(items.len(), 4);
    // Карусельные выдачи попадают в историю выдач радио (не в прослушивание).
    let issued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_issuances WHERE user_id = 'carol' AND mechanism = 'radio'",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert!(issued > 0);

    // Повтор в том же слоте не перестраивает карусели раньше 24 часов и
    // оставляет набор семян тем же.
    let before: Vec<i64> = sqlx::query_scalar(
        "SELECT carousel_updated_at FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' ORDER BY id",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE jobs SET status = 'queued', next_attempt_at = 0 WHERE kind = 'radio_seeds'",
    )
    .execute(&database)
    .await
    .unwrap();
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;
    let after: Vec<i64> = sqlx::query_scalar(
        "SELECT carousel_updated_at FROM radio_stations
             WHERE user_id = 'carol' AND source = 'daily' ORDER BY id",
    )
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(before, after);
    assert_eq!(daily_seed_rows(&database).await.len(), 4);
}

#[tokio::test]
async fn radio_seeds_without_history_and_stale_slot() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    add_user(&database, "carol").await;
    // Old combined work is retired; each real mechanism publishes its own
    // current slot, even when there is no seed because history is empty.
    add_job(&database, "radio_seeds", "carol", "2000-01-01").await;
    let config = ServerConfig::from_env().unwrap();
    drain(&database, &config).await;
    assert_eq!(job_status(&database, "radio_seeds").await.0, "superseded");
    for kind in ["radio_recording", "radio_artist"] {
        let (slot, status): (String, String) =
            sqlx::query_as("SELECT slot,status FROM jobs WHERE kind=? AND scope='carol'")
                .bind(kind)
                .fetch_one(&database)
                .await
                .unwrap();
        let now = clock().unwrap();
        let due = crate::scheduler::calendar::mechanism(
            &mut database.acquire().await.unwrap(),
            kind,
            now,
        )
        .await
        .unwrap();
        assert_eq!((slot, status), (due.slot.date, "succeeded".into()));
    }
    assert!(daily_seed_rows(&database).await.is_empty());
}

#[tokio::test]
async fn catalog_pass_crossing_local_five_cannot_publish_the_unprepared_slot() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("crossing.sqlite"))
        .await
        .unwrap();
    add_user(&db, "alice").await;
    sqlx::query(
        "UPDATE schedule_config SET timezone = 'Asia/Omsk', daily_local_time = '05:00'
         WHERE id = 1",
    )
    .execute(&db)
    .await
    .unwrap();
    let five = "2026-12-11T23:00:00Z"
        .parse::<jiff::Timestamp>()
        .unwrap()
        .as_millisecond();
    let t = std::cell::Cell::new(five - 1);
    crate::scheduler::poll_snapshots_at(
        &db,
        five - 20_000,
        async |now| {
            assert_eq!(now, five - 1);
            t.set(five);
        },
        || Ok(t.get()),
        false,
    )
    .await
    .unwrap();
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(jobs, 0);

    crate::scheduler::poll_snapshots_at(
        &db,
        five - 20_000,
        async |now| assert_eq!(now, five),
        || Ok(t.get()),
        false,
    )
    .await
    .unwrap();
    let slot: String = sqlx::query_scalar("SELECT slot FROM jobs WHERE kind = 'daily_mix'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(slot, "2026-12-12");
}
