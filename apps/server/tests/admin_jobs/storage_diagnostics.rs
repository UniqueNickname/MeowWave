use super::*;

async fn job(router: &axum::Router, owner: &str, id: &serde_json::Value) -> serde_json::Value {
    let (status, queue) = call_key(
        router,
        Method::GET,
        "/v1/admin/storage/queue",
        Some(owner),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| &row["id"] == id)
        .unwrap()
        .clone()
}

pub(super) async fn assert_deferred(router: &axum::Router, owner: &str, id: &serde_json::Value) {
    let row = job(router, owner, id).await;
    assert_eq!(row["diagnostics"]["local_state"], "client_deferred");
    assert_eq!(row["diagnostics"]["local_reason"], "network_connect");
    assert_eq!(row["diagnostics"]["known_sources"], json!(["flacora"]));
}

pub(super) async fn assert_transferring(
    router: &axum::Router,
    owner: &str,
    id: &serde_json::Value,
) {
    let row = job(router, owner, id).await;
    assert_eq!(row["diagnostics"]["local_state"], "transferring");
    assert_eq!(row["kind"], "resolve");
    assert_eq!(row["error_code"], "SOURCE_UNAVAILABLE");
}

pub(super) async fn flacora_descriptor(database: &SqlitePool, recording: &str) {
    sqlx::query(
        "INSERT INTO recording_sources(id,recording_id,provider,external_key)
        VALUES(?,?,'flacora',?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(recording)
    .bind("a".repeat(64))
    .execute(database)
    .await
    .unwrap();
}

pub(super) async fn assert_transient(router: &axum::Router, owner: &str, id: &serde_json::Value) {
    let (status, next) = call_key(
        router,
        Method::POST,
        "/v1/storage/fallback/next",
        Some(owner),
        None,
        Some(&json!({"after_job":"","unavailable_job":id,
            "unavailable_reason":"storage_unavailable"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&next["grant"]["job_id"], id);
    let row = job(router, owner, id).await;
    assert_eq!(row["diagnostics"]["local_state"], "client_online");
    assert_eq!(row["diagnostics"]["local_reason"], "storage_unavailable");
}
