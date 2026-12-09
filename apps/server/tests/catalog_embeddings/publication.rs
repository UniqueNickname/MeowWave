use super::*;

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

    let (status, error) = put(&app, COMET, &token, Some(key), &first).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");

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
