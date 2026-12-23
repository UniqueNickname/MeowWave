#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

use std::{net::SocketAddr, path::Path};

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const PASSWORD: &str = "a synthetic embedding test password";
const MODEL_ID: &str = "laion/clap-htsat-unfused";
const MODEL_VERSION: &str = "1";
const MODEL_DIGEST: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
const CANDIDATE_MODEL_ID: &str = "laion/clap-htsat-unfused-next";
const DISABLED_MODEL_ID: &str = "openlklab/fusion-encoder";
const AURORA: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21";
const COMET: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22";
const COMET_DUP: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23";
const LOCAL_PEER: &str = "127.0.0.1:1234";
const REMOTE_PEER: &str = "8.8.8.8:53";

#[path = "catalog_embeddings/leases.rs"]
mod leases;

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "owner", PASSWORD).await.unwrap();
    let app = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
    let app = desktop_fixture::with_operator(app, database.clone());
    (database, app)
}

/// Каталог с дублем: `COMET_DUP` ссылается на `COMET` через `merged_to`,
/// каноническая запись имеет revision 3. Модели не сидируются (миграция 0038),
/// поэтому реестр заполняет сам тест: допущенная, кандидат и отключённая.
async fn seed(database: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO artists (id, name, sort_key, country, created_at) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'Aria', 'aria', 'RU', 1);
         INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision, merged_to) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 'Aurora', 'aurora', 200000, 'original', 0, 10, 1, NULL),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', 'Comet', 'comet', 180000, 'original', 0, 11, 3, NULL),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 'Comet', 'comet', 180500, 'original', 0, 12, 1,
              '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22');
         INSERT INTO recording_credits (recording_id, position, artist_id, role) VALUES
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e21', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary'),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary'),
             ('4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e23', 0, '4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01', 'primary');
         INSERT INTO embedding_models (id, name, version, dim, manifest, artifact_digest, status, license, created_at, updated_at) VALUES
             ('laion/clap-htsat-unfused', 'CLAP HTSAT Unfused', '1', 4,
              '{\"sample_rate\":48000,\"normalization\":\"l2\"}',
              'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
              'allowed', 'CC0-1.0', 1, 1),
             ('laion/clap-htsat-unfused-next', 'CLAP HTSAT Unfused Next', '2', 4,
              '{\"sample_rate\":48000,\"normalization\":\"l2\"}',
              'ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff',
              'candidate', 'CC0-1.0', 1, 1),
             ('openlklab/fusion-encoder', 'Fusion Encoder', '1', 8,
              '{\"sample_rate\":44100,\"normalization\":\"l2\"}',
              'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee',
              'disabled', 'MIT', 1, 1);",
    )
    .execute(database)
    .await
    .unwrap();
}

async fn login(app: &Router, username: &str, device_id: Uuid) -> String {
    let response = app
        .clone()
        .oneshot(
            Request::post("/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo(LOCAL_PEER.parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({
                        "username": username,
                        "password": PASSWORD,
                        "device": { "id": device_id, "name": "Analysis host", "platform": "windows" }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(
        status,
        StatusCode::OK,
        "login failed: {}",
        String::from_utf8_lossy(&body)
    );
    serde_json::from_slice::<Value>(&body).unwrap()["access_token"]
        .as_str()
        .expect("access token")
        .to_owned()
}

/// Контрибьютор, зарегистрированный по приглашению администратора: роль `user`,
/// то есть доверие 0 при публикации вектора.
async fn contributor(app: &Router) -> String {
    let admin = login(app, "owner", Uuid::new_v4()).await;
    let response = app
        .clone()
        .oneshot(
            Request::post("/v1/admin/invites")
                .header(header::AUTHORIZATION, format!("Bearer {admin}"))
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", Uuid::new_v4().to_string())
                .extension(ConnectInfo(LOCAL_PEER.parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({ "expires_in_seconds": 3600 }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let invite = serde_json::from_slice::<Value>(&body).unwrap()["token"]
        .as_str()
        .expect("invite token")
        .to_owned();

    let device = Uuid::new_v4();
    let response = app
        .clone()
        .oneshot(
            Request::post("/v1/auth/register")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo(LOCAL_PEER.parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({
                        "invite": invite,
                        "username": "contributor",
                        "password": PASSWORD,
                        "device": { "id": device, "name": "Contributor laptop", "platform": "windows" }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let value = serde_json::from_slice::<Value>(&body).unwrap();
    assert_eq!(value["user"]["role"], "user");
    login(app, "contributor", device).await
}

fn embedding_body(model_id: &str, version: &str, digest: &str, vector: &[f64]) -> Value {
    json!({
        "model_id": model_id,
        "model_version": version,
        "artifact_digest": digest,
        "vector": vector,
        "provenance": "worker/audio-analysis",
    })
}

async fn put(
    app: &Router,
    recording_id: &str,
    token: &str,
    key: Option<Uuid>,
    body: &Value,
) -> (StatusCode, Value) {
    put_from(
        app,
        recording_id,
        token,
        key,
        body.to_string().as_bytes(),
        LOCAL_PEER,
    )
    .await
}

async fn put_from(
    app: &Router,
    recording_id: &str,
    token: &str,
    key: Option<Uuid>,
    body: &[u8],
    peer: &str,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(Method::PUT)
        .uri(format!("/v1/catalog/recordings/{recording_id}/embedding"))
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    let response = app
        .clone()
        .oneshot(request.body(Body::from(body.to_vec())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}

async fn scalar(database: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(database)
        .await
        .unwrap()
}

async fn embeddings_for(database: &SqlitePool, recording_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM embeddings WHERE recording_id = ?")
        .bind(recording_id)
        .fetch_one(database)
        .await
        .unwrap()
}

async fn embedding(
    database: &SqlitePool,
    recording_id: &str,
) -> (Vec<u8>, String, i64, Option<String>) {
    sqlx::query_as::<_, (Vec<u8>, String, i64, Option<String>)>(
        "SELECT vector, checksum, trust, updated_by FROM embeddings WHERE recording_id = ? AND model_id = ? AND version = ?",
    )
    .bind(recording_id)
    .bind(MODEL_ID)
    .bind(MODEL_VERSION)
    .fetch_one(database)
    .await
    .unwrap()
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        })
}

fn component(vector: &[u8], index: usize) -> f32 {
    let offset = index * 4;
    f32::from_le_bytes([
        vector[offset],
        vector[offset + 1],
        vector[offset + 2],
        vector[offset + 3],
    ])
}

fn unit_norm(vector: &[u8]) -> f64 {
    (0..vector.len() / 4)
        .map(|index| {
            let value = f64::from(component(vector, index));
            value * value
        })
        .sum::<f64>()
        .sqrt()
}

async fn revision(database: &SqlitePool, recording_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT revision FROM recordings WHERE id = ?")
        .bind(recording_id)
        .fetch_one(database)
        .await
        .unwrap()
}

async fn author_id(database: &SqlitePool, username: &str) -> String {
    sqlx::query_scalar::<_, String>("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_one(database)
        .await
        .unwrap()
}

#[path = "catalog_embeddings/publication.rs"]
mod publication;

#[path = "catalog_embeddings/validation.rs"]
mod validation;
