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

async fn setup(path: &Path) -> (SqlitePool, Router) {
    let database = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&database, "owner", PASSWORD).await.unwrap();
    let app = auth_router(database.clone(), &path.join("test-signing-key"))
        .await
        .unwrap();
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
                        "device": { "id": Uuid::new_v4(), "name": "Contributor laptop", "platform": "windows" }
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
    value["access_token"].as_str().expect("token").to_owned()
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

/// Вектор дубликата публикуется под каноническим ID и не трогает ни revision
/// записи, ни change log: эмбеддинг не является пользовательским изменением.
#[tokio::test]
async fn publishes_canonical_vector_without_touching_revision() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    seed(&database).await;
    let token = login(&app, "owner", Uuid::new_v4()).await;

    let (status, body) = put(
        &app,
        COMET_DUP,
        &token,
        Some(Uuid::new_v4()),
        &embedding_body(
            MODEL_ID,
            MODEL_VERSION,
            MODEL_DIGEST,
            &[3.0, -4.0, 0.0, 0.0],
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "version": 3 }));

    let (vector, checksum, trust, updated_by) = embedding(&database, COMET).await;
    assert_eq!(vector.len(), 4 * 4);
    assert!((f64::from(component(&vector, 0)) - 0.6).abs() < 1e-6);
    assert!((f64::from(component(&vector, 1)) + 0.8).abs() < 1e-6);
    assert!((unit_norm(&vector) - 1.0).abs() < 1e-6);
    assert_eq!(checksum, hex_sha256(&vector));
    assert_eq!(trust, 1);
    assert_eq!(
        updated_by.as_deref(),
        Some(author_id(&database, "owner").await.as_str())
    );

    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embeddings").await,
        1
    );
    assert_eq!(embeddings_for(&database, COMET_DUP).await, 0);
    assert_eq!(revision(&database, COMET).await, 3);
    assert_eq!(revision(&database, COMET_DUP).await, 1);
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM change_log").await,
        0
    );
}

/// Повтор под тем же ключом возвращает сохранённый ответ и не создаёт второй вектор;
/// изменённое тело под тем же ключом — `409 IDEMPOTENCY_MISMATCH`.
#[tokio::test]
async fn replay_returns_stored_response_and_changed_body_conflicts() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    seed(&database).await;
    let token = login(&app, "owner", Uuid::new_v4()).await;
    let key = Uuid::new_v4();
    let first = embedding_body(
        MODEL_ID,
        MODEL_VERSION,
        MODEL_DIGEST,
        &[3.0, -4.0, 0.0, 0.0],
    );

    let (status, body) = put(&app, AURORA, &token, Some(key), &first).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "version": 1 }));

    let (status, replay) = put(&app, AURORA, &token, Some(key), &first).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, body);

    let changed = embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]);
    let (status, error) = put(&app, AURORA, &token, Some(key), &changed).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

    let (vector, ..) = embedding(&database, AURORA).await;
    assert!((f64::from(component(&vector, 0)) - 0.6).abs() < 1e-6);
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embeddings").await,
        1
    );
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embedding_receipts").await,
        1
    );
}

/// Вклад обычного аккаунта получает доверие 0 и перезаписывается таким же вкладом
/// (при равном доверии побеждает последний автор), но не понижает проверенный
/// вектор администратора: он даёт `409 EMBEDDING_TRUST_CONFLICT` и не меняет вектор.
#[tokio::test]
async fn verified_vector_survives_contributor_overwrite() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    seed(&database).await;
    let admin = login(&app, "owner", Uuid::new_v4()).await;
    let contributor = contributor(&app).await;

    let (status, _) = put(
        &app,
        AURORA,
        &contributor,
        Some(Uuid::new_v4()),
        &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, trust, updated_by) = embedding(&database, AURORA).await;
    assert_eq!(trust, 0);
    assert_eq!(
        updated_by.as_deref(),
        Some(author_id(&database, "contributor").await.as_str())
    );

    let (status, _) = put(
        &app,
        AURORA,
        &contributor,
        Some(Uuid::new_v4()),
        &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[0.0, 2.0, 0.0, 0.0]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (vector, _, trust, _) = embedding(&database, AURORA).await;
    assert_eq!(trust, 0);
    assert!((f64::from(component(&vector, 1)) - 1.0).abs() < 1e-6);

    let (status, _) = put(
        &app,
        AURORA,
        &admin,
        Some(Uuid::new_v4()),
        &embedding_body(
            MODEL_ID,
            MODEL_VERSION,
            MODEL_DIGEST,
            &[3.0, -4.0, 0.0, 0.0],
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (vector, checksum, trust, updated_by) = embedding(&database, AURORA).await;
    assert_eq!(trust, 1);
    assert_eq!(
        updated_by.as_deref(),
        Some(author_id(&database, "owner").await.as_str())
    );
    assert!((f64::from(component(&vector, 0)) - 0.6).abs() < 1e-6);

    let (status, error) = put(
        &app,
        AURORA,
        &contributor,
        Some(Uuid::new_v4()),
        &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "EMBEDDING_TRUST_CONFLICT");
    let (vector, kept, trust, _) = embedding(&database, AURORA).await;
    assert_eq!(kept, checksum);
    assert_eq!(trust, 1);
    assert!((f64::from(component(&vector, 0)) - 0.6).abs() < 1e-6);
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embeddings").await,
        1
    );
}

/// Доступ и валидация: внешний пир, отсутствующий ключ, чужая запись, модель вне
/// реестра, модель не в статусе `allowed`, чужой digest, несовпадение размерности,
/// нулевая норма, неконечное значение и лишнее поле отклоняются; в реестре ни
/// векторов, ни receipts.
#[tokio::test]
async fn rejects_foreign_peers_unadmitted_models_and_invalid_vectors() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    seed(&database).await;
    let token = login(&app, "owner", Uuid::new_v4()).await;
    let valid = embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]);

    let (status, error) = put_from(
        &app,
        AURORA,
        &token,
        Some(Uuid::new_v4()),
        valid.to_string().as_bytes(),
        REMOTE_PEER,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(error["code"], "AUTH_FORBIDDEN");

    let (status, error) = put(&app, AURORA, &token, None, &valid).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let (status, error) = put(
        &app,
        &Uuid::new_v4().to_string(),
        &token,
        Some(Uuid::new_v4()),
        &valid,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["code"], "TRACK_NOT_FOUND");

    let cases = [
        // модель не в реестре
        (
            embedding_body(
                "unknown/encoder",
                MODEL_VERSION,
                MODEL_DIGEST,
                &[1.0, 0.0, 0.0, 0.0],
            ),
            StatusCode::NOT_FOUND,
            "EMBEDDING_MODEL_NOT_FOUND",
        ),
        // кандидат ещё не допущен
        (
            embedding_body(CANDIDATE_MODEL_ID, "2", MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]),
            StatusCode::FORBIDDEN,
            "EMBEDDING_MODEL_NOT_ADMITTED",
        ),
        // отключённая модель
        (
            embedding_body(DISABLED_MODEL_ID, MODEL_VERSION, &"e".repeat(64), &[1.0; 8]),
            StatusCode::FORBIDDEN,
            "EMBEDDING_MODEL_NOT_ADMITTED",
        ),
        // digest артефакта не совпадает с реестром
        (
            embedding_body(
                MODEL_ID,
                MODEL_VERSION,
                &"0".repeat(64),
                &[1.0, 0.0, 0.0, 0.0],
            ),
            StatusCode::FORBIDDEN,
            "EMBEDDING_MODEL_NOT_ADMITTED",
        ),
        // размерность не равна dim допущенной модели
        (
            embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0]),
            StatusCode::BAD_REQUEST,
            "VALIDATION_FAILED",
        ),
        // нулевая норма
        (
            embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[0.0, 0.0, 0.0, 0.0]),
            StatusCode::BAD_REQUEST,
            "VALIDATION_FAILED",
        ),
        // пустой вектор
        (
            embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[]),
            StatusCode::BAD_REQUEST,
            "VALIDATION_FAILED",
        ),
    ];
    for (body, expected_status, expected_code) in cases {
        let (status, error) = put(&app, AURORA, &token, Some(Uuid::new_v4()), &body).await;
        assert_eq!(status, expected_status, "{expected_code}");
        assert_eq!(error["code"], expected_code);
    }

    // неконечное значение проходит JSON-парсер, но отсекается валидацией вектора
    let non_finite = format!(
        "{{\"model_id\":\"{MODEL_ID}\",\"model_version\":\"{MODEL_VERSION}\",\
         \"artifact_digest\":\"{MODEL_DIGEST}\",\"vector\":[NaN,0.0,0.0,0.0],\
         \"provenance\":\"worker/audio-analysis\"}}"
    );
    let (status, error) = put_from(
        &app,
        AURORA,
        &token,
        Some(Uuid::new_v4()),
        non_finite.as_bytes(),
        LOCAL_PEER,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let mut extra_field = valid.clone();
    extra_field["sample_rate"] = json!(48_000);
    let (status, error) = put(&app, AURORA, &token, Some(Uuid::new_v4()), &extra_field).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embeddings").await,
        0
    );
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embedding_receipts").await,
        0
    );
    assert_eq!(revision(&database, AURORA).await, 1);
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM change_log").await,
        0
    );
}

/// Batch rate limit считается на аккаунт: 30 публикаций за окно проходят, 31-я
/// даёт `429 RATE_LIMIT_EXCEEDED`, а повтор исходного ключа и после исчерпания
/// возвращает сохранённый ответ, не тратя бюджет.
#[tokio::test]
async fn rate_limits_writes_and_spares_replays() {
    let directory = tempfile::tempdir().unwrap();
    let (database, app) = setup(directory.path()).await;
    seed(&database).await;
    let token = login(&app, "owner", Uuid::new_v4()).await;
    // зеркало приватного EMBEDDING_WRITES_PER_WINDOW в apps/server/src/catalog.rs
    const WINDOW_WRITES: usize = 30;

    let mut first_key = None;
    for index in 0..WINDOW_WRITES {
        let key = Uuid::new_v4();
        if index == 0 {
            first_key = Some(key);
        }
        let (status, _) = put(
            &app,
            AURORA,
            &token,
            Some(key),
            &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "write {}", index + 1);
    }

    let (status, error) = put(
        &app,
        AURORA,
        &token,
        Some(Uuid::new_v4()),
        &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[0.0, 1.0, 0.0, 0.0]),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(error["code"], "RATE_LIMIT_EXCEEDED");

    let (status, body) = put(
        &app,
        AURORA,
        &token,
        first_key,
        &embedding_body(MODEL_ID, MODEL_VERSION, MODEL_DIGEST, &[1.0, 0.0, 0.0, 0.0]),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "version": 1 }));

    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embeddings").await,
        1
    );
    assert_eq!(
        scalar(&database, "SELECT COUNT(*) FROM embedding_receipts").await,
        i64::try_from(WINDOW_WRITES).unwrap()
    );
}
