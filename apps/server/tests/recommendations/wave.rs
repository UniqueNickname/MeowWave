// ADR-15: волна стартует со знакомых 50/50 — четыре знакомые записи чередуются
// с четырьмя новыми на чётных позициях стартового батча.
use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_issuances, seed_likes, REC_FRESH_ONE};
use super::helpers::{familiar_positions, item_ids};
use super::support::{call, login, setup, user_id};

#[tokio::test]
async fn wave_opens_with_half_familiar() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let (liked_one, liked_two, liked_three) =
        (recording_id(40), recording_id(41), recording_id(42));
    let familiar = [
        liked_one.as_str(),
        liked_two.as_str(),
        liked_three.as_str(),
        REC_FRESH_ONE, // уже лайкнута seed_catalog
    ];
    seed_likes(&database, &owner, &familiar[..3]).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(familiar_positions(items, &familiar), vec![0, 2, 4, 6]);

    // История выдач содержит ровно те восемь записей батча.
    let issued = item_ids(items);
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = 'wave' AND day = date('now')
         ORDER BY recording_id",
    )
    .bind(&owner)
    .fetch_all(&database)
    .await
    .unwrap();
    let mut expected = issued.clone();
    expected.sort();
    assert_eq!(stored, expected);
}
#[tokio::test]
async fn wave_session_excludes_recent_issuances() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // 14 записей выданы волной два дня назад: кулдаун семидневного окна действует,
    // остальных как раз хватает на стартовый батч из восьми.
    let cooled: Vec<String> = (40..54).map(recording_id).collect();
    seed_issuances(&database, &owner, "wave", 2, &cooled).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    let issued = item_ids(items);
    assert_eq!(issued.len(), 8);
    for id in &cooled {
        assert!(!issued.contains(id), "{id} в кулдауне");
    }

    // Новые выдачи той же транзакцией попадают в историю на текущие сутки.
    let stored: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = 'wave' AND day = date('now')
         ORDER BY recording_id",
    )
    .bind(&owner)
    .fetch_all(&database)
    .await
    .unwrap();
    let mut expected = issued.clone();
    expected.sort();
    assert_eq!(stored, expected);
}
#[tokio::test]
async fn wave_cooldown_relaxes_when_pool_runs_short() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Весь пул выдан сегодня: семидневное и суточное окна не оставляют кандидатов,
    // поэтому мягкое исключение снимается — сессия всё равно собирает батч.
    let mut all: Vec<String> = (40..59).map(recording_id).collect();
    all.extend([recording_id(60), recording_id(31), recording_id(32)]);
    seed_issuances(&database, &owner, "wave", 0, &all).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    assert_eq!(created["items"].as_array().unwrap().len(), 8);
}

#[tokio::test]
async fn wave_exhausts_instead_of_reissuing_another_version_of_the_same_work() {
    let folder = tempfile::tempdir().unwrap();
    let (db, router) = setup(folder.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let (status, started) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind":"wave"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{started}");
    assert_eq!(started["items"].as_array().unwrap().len(), 8);
    sqlx::raw_sql(
        "INSERT INTO works VALUES ('fixture-common-work','One exact work',1);
         UPDATE recordings SET work_id='fixture-common-work';",
    )
    .execute(&db)
    .await
    .unwrap();
    let id = started["id"].as_str().unwrap();
    let path = format!("/v1/me/recommendations/streams/{id}/next");
    let (status, refill) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"expected_revision":1,"count":5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{refill}");
    assert_eq!(refill["state"], "exhausted");
    assert_eq!(refill["items"], json!([]));
}

#[tokio::test]
async fn wave_adapts_to_qualified_session_plays_but_not_another_devices_history() {
    let folder = tempfile::tempdir().unwrap();
    let (db, router) = setup(folder.path()).await;
    let device = Uuid::new_v4();
    let other_device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    login(&router, "Владелец", other_device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let wave = Uuid::new_v4().to_string();
    let comparison = Uuid::new_v4().to_string();
    let issued = [
        recording_id(40),
        recording_id(41),
        recording_id(50),
        recording_id(51),
    ];
    for stream in [&wave, &comparison] {
        sqlx::query(
            "INSERT INTO recommendation_streams
             (id,user_id,device_id,kind,config_version,revision,issued,last_activity_at,expires_at)
             VALUES (?1,?2,?3,'wave','fixture',1,?4,0,9999999999999)",
        )
        .bind(stream)
        .bind(&owner)
        .bind(device.to_string())
        .bind(serde_json::to_string(&issued).unwrap())
        .execute(&db)
        .await
        .unwrap();
    }
    let now = jiff::Timestamp::now().as_millisecond();
    for (i, id) in issued.iter().enumerate() {
        let source_device = if i < 2 { device } else { other_device };
        sqlx::query(
            "INSERT INTO playback_attempts
               (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
                duration_ms,unique_ms,union_ranges,context,terminal)
             VALUES (?1,?2,?3,?4,1,?5,60000,100000,60000,'[]',?6,'finish')",
        )
        .bind(source_device.to_string())
        .bind(format!("fixture-{i}"))
        .bind(&owner)
        .bind(id)
        .bind(now - 10000 - i as i64)
        .bind(json!({"kind":"wave","id":wave}).to_string())
        .execute(&db)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO taste_recording_feedback (user_id,recording_id) VALUES (?,?)")
        .bind(&owner)
        .bind(recording_id(42))
        .execute(&db)
        .await
        .unwrap();
    let payload = json!({"expected_revision":1,"count":5});
    let request = Uuid::new_v4();
    let path = |id: &str| format!("/v1/me/recommendations/streams/{id}/next");
    let (status, actual) = call(
        &router,
        Method::POST,
        &path(&wave),
        Some(&token),
        Some(request),
        Some(payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{actual}");
    let selected = item_ids(actual["items"].as_array().unwrap());
    let intended: Vec<_> = (43..50).map(recording_id).collect();
    assert!(!selected.is_empty());
    assert!(selected.iter().all(|id| intended.contains(id)), "{actual}");
    let (_, replay) = call(
        &router,
        Method::POST,
        &path(&wave),
        Some(&token),
        Some(request),
        Some(payload.clone()),
    )
    .await;
    assert_eq!(actual, replay);
    let (status, control) = call(
        &router,
        Method::POST,
        &path(&comparison),
        Some(&token),
        Some(Uuid::new_v4()),
        Some(payload),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{control}");
    assert!(item_ids(control["items"].as_array().unwrap())
        .iter()
        .any(|id| !intended.contains(id)));
}

#[tokio::test]
async fn wave_continues_across_many_batches_without_repeats_or_network_enrichment() {
    let folder = tempfile::tempdir().unwrap();
    let (db, router) = setup(folder.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    sqlx::raw_sql(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<64)
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
           SELECT printf('00000000-0000-4000-8000-%012d',i),printf('Track %02d',i),
             printf('%02d',i),'master',i,1 FROM n;
         INSERT INTO recording_sources (id,recording_id,provider,external_key)
           SELECT id,id,'youtube',substr(id,-11) FROM recordings;",
    )
    .execute(&db)
    .await
    .unwrap();
    let jobs_before: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&db)
        .await
        .unwrap();
    let (status, initial) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind":"wave"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{initial}");
    let id = initial["id"].as_str().unwrap();
    let path = format!("/v1/me/recommendations/streams/{id}/next");
    let mut seen: std::collections::HashSet<_> = item_ids(initial["items"].as_array().unwrap())
        .into_iter()
        .collect();
    assert_eq!(seen.len(), 8);
    for revision in 1..=10 {
        let (status, payload) = call(
            &router,
            Method::POST,
            &path,
            Some(&token),
            Some(Uuid::new_v4()),
            Some(json!({"expected_revision":revision,"count":5})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{payload}");
        assert_eq!(payload["revision"], revision + 1);
        let ids = item_ids(payload["items"].as_array().unwrap());
        assert_eq!(ids.len(), 5);
        assert!(ids.into_iter().all(|id| seen.insert(id)));
    }
    assert_eq!(seen.len(), 58);
    let issued: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_issuances WHERE user_id=? AND mechanism='wave'",
    )
    .bind(&owner)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(issued, 58);
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(jobs, jobs_before);
}
