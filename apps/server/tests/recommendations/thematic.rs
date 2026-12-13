// ADR-15: тематические подборки 10/90 — при квоте знакомых 4 из 40 две знакомые
// записи встают на первую и последнюю позицию десяти элементов темы.
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_issuances, seed_likes};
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
    seed_issuances(&database, &owner, "thematic", 5, &penalized).await;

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
    seed_issuances(&database, &owner, "thematic", 9, &stale).await;
    seed_issuances(&database, &owner, "thematic", 5, &fresh).await;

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
async fn thematic_cap_survives_repeated_requests_and_requires_tag_evidence() {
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
    assert_eq!(first["items"].as_array().unwrap().len(), 6);
    assert_eq!(first, collections(&router, &token, "?kind=thematic").await);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM recommendation_runs WHERE user_id = ? AND kind = 'thematic'",
    )
    .bind(&owner)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(count, 6);
    assert!(first["items"].as_array().unwrap().iter().all(|item| {
        let id = item["template_id"].as_str().unwrap();
        id.starts_with("decade_") || id.starts_with("fixture-")
    }));
}
