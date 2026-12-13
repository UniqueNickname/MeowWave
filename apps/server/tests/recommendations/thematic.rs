// ADR-15: тематические подборки 10/90 — при квоте знакомых 4 из 40 две знакомые
// записи встают на первую и последнюю позицию десяти элементов темы.
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_likes};
use super::helpers::{collections, thematic_items};
use super::support::{login, setup, user_id};

#[tokio::test]
async fn thematic_keeps_familiar_to_a_tenth() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let (liked_one, liked_two) = (recording_id(40), recording_id(41));
    let familiar = [liked_one.as_str(), liked_two.as_str()];
    seed_likes(&database, &owner, &familiar).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let familiar_ids: Vec<&str> = familiar.to_vec();
    let positions: Vec<usize> = ids
        .iter()
        .enumerate()
        .filter(|(_, id)| familiar_ids.contains(&id.as_str()))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(positions, vec![0, 9]);
}
#[tokio::test]
async fn thematic_penalty_sinks_last_week_picks() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Пять записей темы выданы пять дней назад: мягкий штраф опускает их в конец,
    // но не исключает — коллекция по-прежнему содержит весь пул из десяти.
    let penalized: Vec<String> = (40..45).map(recording_id).collect();
    seed_thematic_history(&database, &owner, "decade_2010s", 5, &penalized).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let tail = &ids[ids.len() - penalized.len()..];
    for id in &penalized {
        assert!(tail.contains(id), "{id} должна быть в конце подбора");
    }
}
#[tokio::test]
async fn thematic_penalty_expires_after_the_week() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Выдачи девятого дня уже за окном штрафа, пятого дня — внутри него.
    let stale: Vec<String> = (40..45).map(recording_id).collect();
    let fresh: Vec<String> = (45..47).map(recording_id).collect();
    seed_thematic_history(&database, &owner, "decade_2010s", 9, &stale).await;
    seed_thematic_history(&database, &owner, "decade_2010s", 5, &fresh).await;

    let ids = thematic_items(&router, &token, "decade_2010s").await;
    assert_eq!(ids.len(), 10);
    let tail = &ids[ids.len() - fresh.len()..];
    for id in &fresh {
        assert!(tail.contains(id), "{id} должна быть в конце подбора");
    }
    for id in &stale {
        assert!(!tail.contains(id), "{id} вне недельного окна штрафа");
    }
}

#[tokio::test]
async fn thematic_suppresses_duplicate_themes_and_requires_tag_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    for index in 0..8 {
        sqlx::query(
            "INSERT INTO recommendation_templates
             (id, version, title_key, predicate, size, min_candidates)
             VALUES (?, 'fixture', 'fixture', '{\"decade\":2010}', 40, 10)",
        )
        .bind(format!("fixture-{index}"))
        .execute(&database)
        .await
        .unwrap();
    }
    let first = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 2);
    assert_eq!(first, collections(&router, &token, "?kind=thematic").await);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_runs WHERE user_id = ? AND kind = 'thematic'",
    )
    .bind(&owner)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(count, 2);
    assert!(first["items"].as_array().unwrap().iter().all(|item| {
        let id = item["template_id"].as_str().unwrap();
        id.starts_with("decade_") || id.starts_with("fixture-")
    }));
}

#[tokio::test]
async fn saving_snapshot_preserves_order_and_replays_without_duplicate_items() {
    use axum::http::{Method, StatusCode};
    use serde_json::json;

    use super::support::call;

    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let list = collections(&router, &token, "?kind=thematic").await;
    let id = list["items"][0]["id"].as_str().unwrap();
    let expected = super::helpers::all_items(&router, &token, id, 2).await;
    let path = format!("/v1/me/recommendations/collections/{id}/playlist");
    let request = Uuid::new_v4();
    let input = json!({"title":"My collection"});
    let (status, playlist) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(request),
        Some(input.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{playlist}");
    let (status, replay) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(request),
        Some(input),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replay, playlist);
    let tracks: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM playlist_items WHERE playlist_id = ? ORDER BY order_key",
    )
    .bind(playlist["id"].as_str().unwrap())
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(tracks, super::helpers::item_ids(&expected));
    assert_eq!(playlist["item_count"], tracks.len());
    let (status, _) = call(
        &router,
        Method::POST,
        &path,
        Some(&token),
        Some(request),
        Some(json!({"title":"Different title"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn thematic_finds_tagged_tracks_outside_the_daily_candidate_budget() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    // Uncredited newer rows consume the ordinary catalog sample. The targeted
    // theme pool must still reach older tracks with explicit recording tags.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1100)
         INSERT INTO recordings
            (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
         SELECT printf('11111111-1111-4111-8111-%012d', i),
            'Filler', 'filler', 100000, 'master', 0, 100000+i, 1 FROM n",
    )
    .execute(&database)
    .await
    .unwrap();
    let mut expected = seed_tagged_tracks(&database, "Night Drive", 16).await;
    let mut actual = thematic_items(&router, &token, "night_drive").await;
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected);
}

async fn seed_thematic_history(
    database: &sqlx::SqlitePool,
    owner: &str,
    template: &str,
    age: i64,
    tracks: &[String],
) {
    let run = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recommendation_runs
            (id, user_id, kind, slot, template_id, config_version, state, published_at)
         VALUES (?, ?, 'thematic', date('now', ?), ?, 'fixture', 'partial',
                 cast(strftime('%s','now') as integer)*1000 - ?*86400000)",
    )
    .bind(&run)
    .bind(owner)
    .bind(format!("-{age} day"))
    .bind(template)
    .bind(age)
    .execute(database)
    .await
    .unwrap();
    for (position, id) in tracks.iter().enumerate() {
        sqlx::query(
            "INSERT INTO recommendation_run_items (run_id, position, recording_id)
             VALUES (?, ?, ?)",
        )
        .bind(&run)
        .bind(position as i64)
        .bind(id)
        .execute(database)
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn thematic_caps_distinct_themes_across_repeated_requests() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    for index in 0..8 {
        let tag = format!("fixture-theme-{index}");
        sqlx::query(
            "INSERT INTO recommendation_templates
                (id, version, title_key, predicate, size, min_candidates)
             VALUES (?, 'fixture', 'fixture', ?, 40, 15)",
        )
        .bind(&tag)
        .bind(serde_json::json!({"recording_tags_any": [&tag]}).to_string())
        .execute(&database)
        .await
        .unwrap();
        seed_tagged_tracks(&database, &tag, 15).await;
    }
    let first = collections(&router, &token, "?kind=thematic").await;
    assert_eq!(first["items"].as_array().unwrap().len(), 6);
    assert_eq!(first, collections(&router, &token, "?kind=thematic").await);
}

#[tokio::test]
async fn thematic_uses_familiar_tracks_when_discovery_candidates_run_out() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let expected = seed_tagged_tracks(&database, "night drive", 16).await;
    seed_likes(
        &database,
        &owner,
        &expected.iter().map(String::as_str).collect::<Vec<_>>(),
    )
    .await;
    let actual = thematic_items(&router, &token, "night_drive").await;
    assert_eq!(actual.len(), 16);
    assert!(actual.iter().all(|id| expected.contains(id)));
}

async fn seed_tagged_tracks(database: &sqlx::SqlitePool, tag: &str, count: usize) -> Vec<String> {
    let artist = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id, name, sort_key, created_at) VALUES (?, 'Night artist', 'night artist', 1)")
        .bind(&artist)
        .execute(database)
        .await
        .unwrap();
    let mut expected = Vec::new();
    for index in 0..count {
        let id = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO recordings
                (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
             VALUES (?, ?, ?, 100000, 'master', 0, 1, 1)",
        )
        .bind(&id)
        .bind(format!("{tag} {index}"))
        .bind(format!("{tag} {index}"))
        .execute(database)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO recording_credits (recording_id, position, artist_id, role)
             VALUES (?, 0, ?, 'credited')",
        )
        .bind(&id)
        .bind(&artist)
        .execute(database)
        .await
        .unwrap();
        sqlx::query("INSERT INTO recording_tags (recording_id, tag, weight) VALUES (?, ?, 1)")
            .bind(&id)
            .bind(tag)
            .execute(database)
            .await
            .unwrap();
        expected.push(id);
    }
    expected
}
