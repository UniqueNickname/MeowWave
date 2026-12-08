// Снимки рекомендаций и семян радио: актуальные слоты публикуются, устаревшие
// закрываются как superseded, карусели daily-станций строятся из истории.

use crate::config::ServerConfig;
use crate::recommendations::{daily_slot, slot_hour_ms, weekly_slot};
use crate::scheduler::{clock, poll};

use super::fixtures::{add_job, add_radio_seed_fixture, add_user, daily_seed_rows, job_status};

#[tokio::test]
async fn poll_publishes_current_slots_and_supersedes_stale_ones() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite")).await;
    let database = database.unwrap();
    add_user(&database, "alice").await;
    let now = clock().unwrap();
    let hour_ms = {
        let mut connection = database.acquire().await.unwrap();
        slot_hour_ms(&mut connection).await.unwrap()
    };
    add_job(&database, "daily_mix", "alice", &daily_slot(now, hour_ms)).await;
    add_job(
        &database,
        "weekly_releases",
        "alice",
        &weekly_slot(now, hour_ms),
    )
    .await;
    add_job(&database, "thematic", "alice", "2000-01-01").await;
    add_job(&database, "taste_refresh", "alice", "current").await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

    assert_eq!(job_status(&database, "daily_mix").await.0, "succeeded");
    assert_eq!(
        job_status(&database, "weekly_releases").await.0,
        "succeeded"
    );
    assert_eq!(job_status(&database, "thematic").await.0, "superseded");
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
            ("daily_mix".to_owned(), daily_slot(now, hour_ms)),
            ("weekly_releases".to_owned(), weekly_slot(now, hour_ms)),
        ]
    );
}

#[tokio::test]
async fn radio_seeds_materializes_daily_station_carousels() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("scheduler.sqlite"))
        .await
        .unwrap();
    let now = clock().unwrap();
    let day = daily_slot(now, 0);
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
    let hour_ms = {
        let mut connection = database.acquire().await.unwrap();
        slot_hour_ms(&mut connection).await.unwrap()
    };
    add_job(&database, "radio_seeds", "carol", &daily_slot(now, hour_ms)).await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();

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

    // Повтор в том же слоте не перестраивает карусели раньше 72 часов и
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
    poll(&database, &config).await.unwrap();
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
    let now = clock().unwrap();
    let hour_ms = {
        let mut connection = database.acquire().await.unwrap();
        slot_hour_ms(&mut connection).await.unwrap()
    };
    // Устаревший слот закрывается как superseded, текущий — без семян:
    // карусель пуста, доступен ручной старт (docs/RADIO.md).
    add_job(&database, "radio_seeds", "carol", "2000-01-01").await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();
    assert_eq!(job_status(&database, "radio_seeds").await.0, "superseded");
    add_job(&database, "radio_seeds", "carol", &daily_slot(now, hour_ms)).await;
    let config = ServerConfig::from_env().unwrap();
    poll(&database, &config).await.unwrap();
    assert_eq!(job_status(&database, "radio_seeds").await.0, "succeeded");
    assert!(daily_seed_rows(&database).await.is_empty());
}
