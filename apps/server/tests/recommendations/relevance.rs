use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use super::embeddings::seed_embedding;
use super::fixtures::{recording_id, seed_catalog, seed_likes};
use super::support::{call, login, setup, user_id};

fn vector(x: f32, y: f32) -> Vec<u8> {
    [x, y, 0.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}

async fn add_vector(db: &SqlitePool, id: &str, seed: &str, x: f32, y: f32) {
    sqlx::query(
        "INSERT INTO embeddings (recording_id,model_id,version,dim,vector,checksum,provenance,created_at,trust)
         SELECT ?,model_id,version,dim,?,checksum,provenance,created_at,trust
         FROM embeddings WHERE recording_id=?",
    )
    .bind(id).bind(vector(x, y)).bind(seed).execute(db).await.unwrap();
}

async fn radio(router: &axum::Router, token: &str, seed: &str, refresh: bool) -> Value {
    let (status, batch) = call(
        router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(token),
        Some(Uuid::new_v4()),
        Some(json!({"kind": "radio", "seed_kind": "recording", "seed_id": seed, "refresh_radio": refresh})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");
    batch
}

#[tokio::test]
async fn acoustic_neighbor_beats_favorite_ballad_and_fallback_never_undoes_exclusion() {
    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let seed = recording_id(40);
    let ballad = recording_id(41);
    let zero = recording_id(42);
    let missing = recording_id(43);
    let match_audio = recording_id(50);
    let match_tag = recording_id(51);
    seed_likes(&db, &owner, &[&ballad, &zero]).await;
    seed_embedding(&db, &seed, &vector(1.0, 0.0)).await;
    add_vector(&db, &ballad, &seed, -0.90, 0.44).await;
    add_vector(&db, &zero, &seed, 0.0, 1.0).await;
    add_vector(&db, &match_audio, &seed, 0.98, 0.20).await;

    // Misleading strong provider relation for the known bad acoustic match.
    sqlx::query("INSERT INTO recommendation_track_relations VALUES (?, ?, 0)")
        .bind(&seed)
        .bind(&ballad)
        .execute(&db)
        .await
        .unwrap();
    for (id, tag) in [
        (&seed, "rock"),
        (&ballad, "ballad"),
        (&match_audio, "ambient"),
        (&match_tag, "rock"),
    ] {
        sqlx::query("INSERT INTO recording_tags VALUES (?, ?, 1.0)")
            .bind(id)
            .bind(tag)
            .execute(&db)
            .await
            .unwrap();
    }
    // Leave one same-artist candidate with missing evidence. Other songs
    // are a different style, so test assertions do not depend on jitter.
    for id in (44..50).map(recording_id) {
        sqlx::query("INSERT INTO recording_tags VALUES (?, 'ballad', 1.0)")
            .bind(id)
            .execute(&db)
            .await
            .unwrap();
    }
    // Make the tag match available to the otherwise independent fallback.
    let first = radio(&router, &token, &seed, false).await;
    let items = first["items"].as_array().unwrap();
    assert_eq!(items[0]["recording_id"], seed);
    assert_eq!(items[1]["recording_id"], match_audio, "{first}");
    assert_eq!(items[1]["scoring_source"]["kind"], "embedding");
    assert!(items
        .iter()
        .all(|x| x["recording_id"] != ballad && x["recording_id"] != zero));
    assert!(
        items.iter().any(|x| x["recording_id"] == missing),
        "{first}"
    );
    assert!(items
        .iter()
        .any(|x| x["recording_id"] == match_tag && x["scoring_source"]["kind"] == "tags"));

    sqlx::query(
        "INSERT INTO disliked_artists SELECT ?, artist_id FROM recording_credits
         WHERE recording_id=? AND role='credited'",
    )
    .bind(&owner)
    .bind(&match_audio)
    .execute(&db)
    .await
    .unwrap();
    let unchanged = radio(&router, &token, &seed, false).await;
    assert_eq!(unchanged["items"], first["items"]);
    let second = radio(&router, &token, &seed, true).await;
    assert_eq!(second["snapshot_revision"], 2);
    let items = second["items"].as_array().unwrap();
    assert!(items.iter().all(|x| x["recording_id"] != match_audio
        && x["recording_id"] != match_tag
        && x["recording_id"] != ballad));
}

#[tokio::test]
async fn artist_radio_uses_two_acoustic_directions_from_different_releases() {
    let directory = tempfile::tempdir().unwrap();
    let (db, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &device.to_string()).await;
    let recent = recording_id(49);
    let release_two = recording_id(40);
    let x_neighbor = recording_id(50);
    let y_neighbor = recording_id(32);
    let release: String =
        sqlx::query_scalar("SELECT release_id FROM release_tracks WHERE recording_id=?")
            .bind(&y_neighbor)
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("UPDATE release_tracks SET release_id=?, position=50 WHERE recording_id=?")
        .bind(release)
        .bind(&release_two)
        .execute(&db)
        .await
        .unwrap();
    let artist: String =
        sqlx::query_scalar("SELECT artist_id FROM recording_credits WHERE recording_id=?")
            .bind(&recent)
            .fetch_one(&db)
            .await
            .unwrap();
    seed_embedding(&db, &recent, &vector(1.0, 0.0)).await;
    add_vector(&db, &release_two, &recent, 0.0, 1.0).await;
    add_vector(&db, &x_neighbor, &recent, 0.99, 0.05).await;
    add_vector(&db, &y_neighbor, &recent, 0.05, 0.99).await;
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind": "radio", "seed_kind": "artist", "seed_id": artist})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");
    let items = batch["items"].as_array().unwrap();
    for id in [x_neighbor, y_neighbor] {
        assert!(
            items
                .iter()
                .any(|c| c["recording_id"] == id && c["scoring_source"]["kind"] == "embedding"),
            "{batch}"
        );
    }
}
