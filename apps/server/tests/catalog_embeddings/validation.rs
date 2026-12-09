use super::*;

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
