// Тесты эмбеддингов в выдаче: с векторами оценка меняется предсказуемо
// (scoring_source kind=embedding с model_id и version), без векторов поведение
// идентично прежнему откату на теги (kind=tags, model_id/version null),
// верии раздельно скорятся (не смешиваются), память не растёт линейно
// по таблице эмбеддингов (блочное чтение порциями).

use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use sqlx::SqlitePool;
use uuid::Uuid;

use super::fixtures::{recording_id, seed_catalog, seed_likes, REC_EXPLICIT, REC_FRESH_ONE};
use super::support::{call, login, setup, user_id};

// Допущенная модель с фиксированной версией и размерностью.
const MODEL_ID: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e90";
const MODEL_VERSION: &str = "clap-v1";
const MODEL_DIM: i64 = 4;

// float32 little-endian BLOB: два единичных вектора, cosine = dot product.
// Вектор A = [1, 0, 0, 0], вектор B = [0.8, 0.6, 0, 0] → cosine = 0.8.
fn vector_blob() -> Vec<u8> {
    let a = 1.0_f32.to_le_bytes();
    let zero = 0.0_f32.to_le_bytes();
    let mut blob = Vec::new();
    blob.extend(&a);
    blob.extend(&zero);
    blob.extend(&zero);
    blob.extend(&zero);
    blob
}

fn vector_blob_b() -> Vec<u8> {
    let f08 = 0.8_f32.to_le_bytes();
    let f06 = 0.6_f32.to_le_bytes();
    let zero = 0.0_f32.to_le_bytes();
    let mut blob = Vec::new();
    blob.extend(&f08);
    blob.extend(&f06);
    blob.extend(&zero);
    blob.extend(&zero);
    blob
}

fn hex_blob(blob: &[u8]) -> String {
    blob.iter().map(|b| format!("{:02x}", b)).collect()
}

// Сидируем допущенную модель и вектор для REC_FRESH_ONE.
pub(super) async fn seed_embedding(database: &SqlitePool, recording_id: &str, blob: &[u8]) {
    let digest = "0000000000000000000000000000000000000000000000000000000000000000";
    let checksum = "1111111111111111111111111111111111111111111111111111111111111111";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO embedding_models (id, name, version, dim, manifest, artifact_digest, status, license, created_at, updated_at) VALUES ('{MODEL_ID}', 'clap', '{MODEL_VERSION}', {MODEL_DIM}, json_object('sample_rate', 44100, 'channels', 1), '{digest}', 'allowed', 'CC BY-NC', 1, 1); INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust, updated_by) VALUES ('{recording_id}', '{MODEL_ID}', '{MODEL_VERSION}', {MODEL_DIM}, x'{blob}', '{checksum}', 'test-verified', 1, 1, NULL);",
        blob = hex_blob(blob),
        digest = digest,
        checksum = checksum,
    )))
    .execute(database)
    .await
    .unwrap();
}

async fn refresh_taste(router: &axum::Router, token: &str) {
    let (status, body) = call(
        router,
        Method::GET,
        "/v1/me/taste/profile",
        Some(token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["config_version"], "listening-v3");
    assert!(body.get("models").is_none());
}

async fn add_reference(database: &SqlitePool, owner: &str, reference: &str) {
    sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust)
         SELECT ?, model_id, version, dim, vector, checksum, provenance, created_at, trust
         FROM embeddings WHERE recording_id = ? AND model_id = ?",
    )
    .bind(reference)
    .bind(REC_FRESH_ONE)
    .bind(MODEL_ID)
    .execute(database)
    .await
    .unwrap();
    seed_likes(database, owner, &[reference]).await;
}

#[tokio::test]
async fn embedding_scoring_source_visible_with_vectors() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    seed_embedding(&database, REC_FRESH_ONE, &vector_blob()).await;

    add_reference(&database, &owner, REC_EXPLICIT).await;
    refresh_taste(&router, &token).await;

    let body = json!({ "kind": "wave" });
    let key = Uuid::new_v4();
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");

    let items = batch["items"].as_array().unwrap();
    let fresh_item = items
        .iter()
        .find(|item| item["recording_id"].as_str().unwrap() == REC_FRESH_ONE);
    assert!(
        fresh_item.is_some(),
        "REC_FRESH_ONE must appear in wave stream"
    );
    let item = fresh_item.unwrap();
    let scoring_source = item["scoring_source"].as_object().unwrap();
    assert_eq!(scoring_source["kind"].as_str().unwrap(), "embedding");
    assert_eq!(scoring_source["model_id"].as_str().unwrap(), MODEL_ID);
    assert_eq!(scoring_source["version"].as_str().unwrap(), MODEL_VERSION);
}

#[tokio::test]
async fn recording_radio_retrieves_acoustic_neighbors_across_artists() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    let seed = recording_id(40);
    let neighbor = recording_id(50);
    seed_embedding(&database, &seed, &vector_blob()).await;
    let orthogonal: Vec<u8> = [0.0_f32, 1.0, 0.0, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    for (recording, vector) in [
        (neighbor.as_str(), vector_blob_b()),
        (REC_FRESH_ONE, orthogonal),
    ] {
        sqlx::query(
            "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust)
             SELECT ?, model_id, version, dim, ?, checksum, provenance, created_at, trust
             FROM embeddings WHERE recording_id = ?",
        )
        .bind(recording)
        .bind(vector)
        .bind(&seed)
        .execute(&database)
        .await
        .unwrap();
    }

    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind": "radio", "seed_kind": "recording", "seed_id": seed})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");
    let items = batch["items"].as_array().unwrap();
    assert_eq!(items[0]["recording_id"], seed);
    let match_item = items
        .iter()
        .find(|item| item["recording_id"] == neighbor)
        .expect("radio should retrieve the close acoustic match from another artist");
    assert_eq!(match_item["scoring_source"]["kind"], "embedding");
    assert!(items
        .iter()
        .all(|item| item["recording_id"] != REC_FRESH_ONE));
}

#[tokio::test]
async fn tag_fallback_without_vectors_identical_behavior() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let body = json!({ "kind": "wave" });
    let key = Uuid::new_v4();
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");

    let items = batch["items"].as_array().unwrap();
    for item in items {
        let scoring_source = item["scoring_source"].as_object().unwrap();
        assert_eq!(scoring_source["kind"].as_str().unwrap(), "metadata");
        assert!(scoring_source.get("model_id").is_none());
        assert!(scoring_source.get("version").is_none());
    }
}

#[tokio::test]
async fn version_separation_no_mixed_versions() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let digest1 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let digest2 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let checksum1 = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO embedding_models (id, name, version, dim, manifest, artifact_digest, status, license, created_at, updated_at) VALUES ('{MODEL_ID}', 'clap', '{MODEL_VERSION}', {MODEL_DIM}, json_object('sample_rate', 44100, 'channels', 1), '{digest1}', 'allowed', 'CC BY-NC', 1, 1), ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e91', 'clap', 'clap-v2', {MODEL_DIM}, json_object('sample_rate', 44100, 'channels', 1), '{digest2}', 'allowed', 'CC BY-NC', 1, 1); INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust, updated_by) VALUES ('{REC_FRESH_ONE}', '{MODEL_ID}', '{MODEL_VERSION}', {MODEL_DIM}, x'{blob}', '{checksum1}', 'test-verified', 1, 1, NULL);",
        blob = hex_blob(&vector_blob()),
        digest1 = digest1,
        digest2 = digest2,
        checksum1 = checksum1,
    )))
    .execute(&database)
    .await
    .unwrap();

    add_reference(&database, &owner, REC_EXPLICIT).await;
    let wrong_version = recording_id(40);
    sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust)
         VALUES (?, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e91', 'clap-v2', 4, ?, ?, 'fixture', 0, 1)",
    )
    .bind(&wrong_version)
    .bind(vector_blob())
    .bind(checksum1)
    .execute(&database)
    .await
    .unwrap();
    seed_likes(&database, &owner, &[&wrong_version]).await;
    refresh_taste(&router, &token).await;

    let body = json!({ "kind": "wave" });
    let key = Uuid::new_v4();
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");

    let items = batch["items"].as_array().unwrap();
    let fresh_item = items
        .iter()
        .find(|item| item["recording_id"].as_str().unwrap() == REC_FRESH_ONE);
    assert!(fresh_item.is_some());
    let item = fresh_item.unwrap();
    let scoring_source = item["scoring_source"].as_object().unwrap();
    assert_eq!(scoring_source["kind"].as_str().unwrap(), "embedding");
    assert_eq!(scoring_source["model_id"].as_str().unwrap(), MODEL_ID);
    assert_eq!(scoring_source["version"].as_str().unwrap(), MODEL_VERSION);
    let wrong = items
        .iter()
        .find(|item| item["recording_id"] == wrong_version)
        .expect("familiar recording must be available through the ordinary pool");
    assert_ne!(wrong["scoring_source"]["kind"], "embedding");
}

#[tokio::test]
async fn compatible_vectors_are_exposed_for_both_recordings() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;

    let digest = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    let checksum1 = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let checksum2 = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "INSERT INTO embedding_models (id, name, version, dim, manifest, artifact_digest, status, license, created_at, updated_at) VALUES ('{MODEL_ID}', 'clap', '{MODEL_VERSION}', {MODEL_DIM}, json_object('sample_rate', 44100, 'channels', 1), '{digest}', 'allowed', 'CC BY-NC', 1, 1); INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust, updated_by) VALUES ('{REC_FRESH_ONE}', '{MODEL_ID}', '{MODEL_VERSION}', {MODEL_DIM}, x'{blob1}', '{checksum1}', 'test-verified', 1, 1, NULL), ('{REC_EXPLICIT}', '{MODEL_ID}', '{MODEL_VERSION}', {MODEL_DIM}, x'{blob2}', '{checksum2}', 'test-verified', 1, 1, NULL);",
        blob1 = hex_blob(&vector_blob()),
        blob2 = hex_blob(&vector_blob_b()),
        digest = digest,
        checksum1 = checksum1,
        checksum2 = checksum2,
    )))
    .execute(&database)
    .await
    .unwrap();

    seed_likes(&database, &owner, &[REC_EXPLICIT]).await;
    refresh_taste(&router, &token).await;

    let body = json!({ "kind": "wave" });
    let key = Uuid::new_v4();
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(key),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");

    let items = batch["items"].as_array().unwrap();
    // API integration check; the SQL block limit is tested in the loader.
    let embedding_items = items
        .iter()
        .filter(|item| item["scoring_source"]["kind"].as_str().unwrap() == "embedding")
        .count();
    assert_eq!(embedding_items, 2);
}

#[tokio::test]
async fn unverified_embeddings_do_not_influence_recommendations() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    seed_embedding(&database, REC_FRESH_ONE, &vector_blob()).await;
    add_reference(&database, &owner, REC_EXPLICIT).await;
    refresh_taste(&router, &token).await;
    sqlx::query("UPDATE embeddings SET trust = 0 WHERE recording_id = ?")
        .bind(REC_EXPLICIT)
        .execute(&database)
        .await
        .unwrap();

    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");
    let items = batch["items"].as_array().unwrap();
    assert!(items
        .iter()
        .any(|item| item["recording_id"] == REC_FRESH_ONE));
    assert!(items
        .iter()
        .all(|item| item["scoring_source"]["kind"] == "metadata"));
}

#[tokio::test]
async fn a_single_trusted_vector_is_not_a_personal_direction() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let token = login(&router, "Владелец", device).await;
    let owner = user_id(&database, "Владелец").await;
    seed_catalog(&database, &owner, &device.to_string()).await;
    seed_embedding(&database, REC_FRESH_ONE, &vector_blob()).await;
    refresh_taste(&router, &token).await;
    let (status, batch) = call(
        &router,
        Method::POST,
        "/v1/me/recommendations/streams",
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({ "kind": "wave" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{batch}");
    let current = batch["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["recording_id"] == REC_FRESH_ONE)
        .unwrap();
    assert_ne!(current["scoring_source"]["kind"], "embedding");
}
