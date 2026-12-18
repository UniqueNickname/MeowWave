use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_likes, seed_recent_listens, REC_FRESH_ONE};
use super::helpers::{familiar_positions, item_ids};
use super::support::{call, login, setup, user_id};

async fn link_seed_artist(database: &sqlx::SqlitePool) {
    sqlx::query(
        "INSERT INTO recommendation_artist_relations
         SELECT seed.artist_id, artist.id FROM recording_credits seed
         JOIN artists artist ON artist.id <> seed.artist_id
         WHERE seed.recording_id = ?",
    )
    .bind(recording_id(40))
    .execute(database)
    .await
    .unwrap();
}

#[tokio::test]
async fn radio_station_seed_opens_carousel() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    link_seed_artist(&database).await;
    let seed = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e40".to_owned();

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], "partial");
    assert_eq!(created["target_size"], 50);
    assert_eq!(created["snapshot_revision"], 1);
    let items = created["items"].as_array().unwrap();
    assert!((9..50).contains(&items.len()));
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя открывает карусель

    let (status, radios) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/radios",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(radios["items"].as_array().unwrap().len(), 1);
    assert_eq!(radios["items"][0]["seed_kind"], json!("recording"));
    assert_eq!(radios["items"][0]["seed_id"], json!(seed));
    assert_eq!(radios["items"][0]["source"], json!("user"));
    assert_eq!(created["station_id"], radios["items"][0]["id"]);
    assert_ne!(created["station_id"], created["id"]);

    // Второй поток с тем же семенем переиспользует станцию.
    let (status, restarted) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(restarted["station_id"], created["station_id"]);
    assert_ne!(restarted["id"], created["id"]);
    assert_eq!(restarted["snapshot_revision"], created["snapshot_revision"]);
    assert_eq!(restarted["items"], created["items"]);
    let (status, radios) = call(
        &router,
        Method::GET,
        "/v1/me/recommendations/radios",
        Some(&token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(radios["items"].as_array().unwrap().len(), 1);

    // Семя несуществующей записи — 404.
    let (status, missing) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": Uuid::new_v4() })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["code"], json!("TRACK_NOT_FOUND"));
}
// A small configured target still applies the 20/80 quota before fallbacks.
#[tokio::test]
async fn radio_fills_eighty_percent_fresh_when_candidates_allow_it() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    sqlx::query("UPDATE radio_snapshot_config SET target_size=8")
        .execute(&database)
        .await
        .unwrap();
    link_seed_artist(&database).await;
    let seed = recording_id(40);
    let (liked_one, liked_two) = (recording_id(41), recording_id(42));
    let familiar = [liked_one.as_str(), liked_two.as_str(), REC_FRESH_ONE];
    seed_likes(&database, &owner, &familiar[..2]).await; // REC_FRESH_ONE уже лайкнута

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя не из знакомых
    assert_eq!(familiar_positions(items, &familiar), vec![1, 6]);
}
#[tokio::test]
async fn radio_carousel_excludes_recently_heard() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    sqlx::query("UPDATE radio_snapshot_config SET target_size=8")
        .execute(&database)
        .await
        .unwrap();
    link_seed_artist(&database).await;
    let seed = recording_id(40);
    let heard = [recording_id(41), recording_id(42), recording_id(43)];
    // Явно выбранное семя тоже слушано недавно, но окно на него не действует.
    let mut listened = vec![seed.clone()];
    listened.extend(heard.iter().cloned());
    seed_recent_listens(&database, &owner, &device.to_string(), &listened).await;

    let (status, created) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "recording", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["state"], json!("ready"));
    let items = created["items"].as_array().unwrap();
    assert_eq!(items.len(), 8); // запуск радио — 8 элементов
    assert_eq!(items[0]["recording_id"], json!(seed)); // семя вне окна прослушивания
    let issued = item_ids(items);
    for id in heard {
        assert!(!issued.contains(&id), "{id} слушана недавно");
    }
}

#[tokio::test]
async fn artist_radio_uses_confirmed_neighbors_and_never_issues_the_session_again() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    sqlx::query("UPDATE radio_snapshot_config SET target_size=8")
        .execute(&database)
        .await
        .unwrap();
    let seed: String =
        sqlx::query_scalar("SELECT artist_id FROM recording_credits WHERE recording_id = ?")
            .bind(recording_id(40))
            .fetch_one(&database)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO recommendation_artist_relations
        SELECT ?, artist_id FROM recording_credits WHERE recording_id = ?",
    )
    .bind(&seed)
    .bind(recording_id(50))
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("DELETE FROM device_availability")
        .execute(&database)
        .await
        .unwrap();

    let (status, stream) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "radio", "seed_kind": "artist", "seed_id": seed })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{stream}");
    let first = item_ids(stream["items"].as_array().unwrap());
    assert_eq!(first.len(), 8);
    let main = (40..50)
        .filter(|index| first.contains(&recording_id(*index)))
        .count();
    assert!((2..=3).contains(&main));
    assert!(!first.contains(&REC_FRESH_ONE.to_owned()));
    let url = format!(
        "/v1/me/recommendations/streams/{}/next",
        stream["id"].as_str().unwrap()
    );
    let (status, next) = call(
        &router,
        Method::POST,
        &url,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"expected_revision": 1, "count": 5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    assert_eq!(next["station_id"], stream["station_id"]);
    assert_eq!(next["snapshot_revision"], stream["snapshot_revision"]);
    assert_eq!(next["state"], "exhausted");
    assert!(item_ids(next["items"].as_array().unwrap()).is_empty());
}

#[tokio::test]
async fn recording_radio_does_not_fill_missing_neighbors_with_unrelated_library() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    sqlx::query("DELETE FROM recording_credits WHERE recording_id = ?")
        .bind(recording_id(32))
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("DELETE FROM device_availability")
        .execute(&database)
        .await
        .unwrap();

    let (status, stream) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind": "radio", "seed_kind": "recording", "seed_id": REC_FRESH_ONE})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{stream}");
    let initial = item_ids(stream["items"].as_array().unwrap());
    assert_eq!(initial, [REC_FRESH_ONE]);
    assert_eq!(stream["state"], "partial");
    let url = format!(
        "/v1/me/recommendations/streams/{}/next",
        stream["id"].as_str().unwrap()
    );
    let (status, next) = call(
        &router,
        Method::POST,
        &url,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"expected_revision": 1, "count": 5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{next}");
    let refill = item_ids(next["items"].as_array().unwrap());
    assert!(refill.is_empty());
    assert_eq!(next["state"], "exhausted");
}
