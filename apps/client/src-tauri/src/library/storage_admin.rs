//! Owner-only Storage operations through the existing native account session.
//! No long-lived node credential is returned to the webview.
use reqwest::{RequestBuilder, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;

use super::{endpoint, send_empty, AuthClient, AuthError};

const OVERVIEW_LIMIT: usize = 512 * 1024;

#[tauri::command]
pub(crate) async fn storage_admin_overview(
    state: State<'_, AuthClient>,
) -> Result<Option<Value>, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let policy: Value = match session
        .request_json(&state, "v1/admin/storage/policy", 8192, |url| {
            state.http.get(url)
        })
        .await
    {
        Ok(policy) => policy,
        Err(AuthError::AuthForbidden) => return Ok(None),
        Err(error) => return Err(error),
    };
    let nodes: Value = session
        .request_json(&state, "v1/admin/storage/nodes", OVERVIEW_LIMIT, |url| {
            state.http.get(url)
        })
        .await?;
    let queue: Value = session
        .request_json(&state, "v1/admin/storage/queue", OVERVIEW_LIMIT, |url| {
            state.http.get(url)
        })
        .await?;
    Ok(Some(
        json!({"policy": policy, "nodes": nodes, "queue": queue}),
    ))
}

#[tauri::command]
pub(crate) async fn storage_admin_source_statistics(
    state: State<'_, AuthClient>,
) -> Result<Option<Value>, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    match session
        .request_json(&state, "v1/admin/storage/source-statistics", 8192, |url| {
            state.http.get(url)
        })
        .await
    {
        Ok(value) => Ok(Some(value)),
        Err(AuthError::AuthForbidden) => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StoragePolicy {
    auto_fill_enabled: bool,
    revision: i64,
    disk_budget_bytes: i64,
    max_concurrent_jobs: i64,
}

#[tauri::command]
pub(crate) async fn storage_admin_policy(
    state: State<'_, AuthClient>,
    policy: StoragePolicy,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let key = Uuid::new_v4().to_string();
    session
        .request_json(&state, "v1/admin/storage/policy", 8192, |url| {
            state
                .http
                .put(url)
                .header("Idempotency-Key", &key)
                .json(&policy)
        })
        .await
}

async fn post(state: &AuthClient, path: &str, body: Value) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let key = Uuid::new_v4().to_string();
    session
        .request_json(state, path, 8192, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", &key)
                .json(&body)
        })
        .await
}

#[tauri::command]
pub(crate) async fn storage_admin_batch(state: State<'_, AuthClient>) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/batches",
        json!({"scope": "all_intents"}),
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_cancel(
    state: State<'_, AuthClient>,
    batch_id: Uuid,
) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/batches/cancel",
        json!({"batch_id": batch_id}),
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_cancel_job(
    state: State<'_, AuthClient>,
    job_id: String,
) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/jobs/cancel",
        json!({"job_id": job_id}),
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_clear_history(
    state: State<'_, AuthClient>,
) -> Result<Value, AuthError> {
    post(&state, "v1/admin/storage/queue/clear", json!({})).await
}

#[tauri::command]
pub(crate) async fn storage_admin_retry(
    state: State<'_, AuthClient>,
    job_id: String,
) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/jobs/retry",
        json!({"job_id": job_id}),
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_pairing(
    state: State<'_, AuthClient>,
    node_id: Uuid,
    storage_endpoint: String,
    role: Option<String>,
    display_name: Option<String>,
) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/pairings",
        json!({
            "node_id": node_id,
            "endpoint": storage_endpoint,
            "role": role,
            "display_name": display_name,
        }),
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_revoke(
    state: State<'_, AuthClient>,
    node_id: Uuid,
) -> Result<(), AuthError> {
    change_storage_node(&state, &format!("v1/admin/storage/nodes/{node_id}")).await
}

#[tauri::command]
pub(crate) async fn storage_admin_forget(
    state: State<'_, AuthClient>,
    node_id: Uuid,
) -> Result<(), AuthError> {
    change_storage_node(&state, &format!("v1/admin/storage/nodes/{node_id}/forget")).await
}

async fn send_node_request(
    state: &AuthClient,
    path: &str,
    request: impl Fn(&str, Url) -> RequestBuilder,
) -> Result<(), AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let url = endpoint(&session.origin, path)?;
    let key = Uuid::new_v4().to_string();
    let make = |access: &str| request(access, url.clone()).header("Idempotency-Key", &key);
    let result = match send_empty(make(&session.access)).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => send_empty(make(&session.access)).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    session.handle_auth_result(&state.data_root, result)
}

async fn change_storage_node(state: &AuthClient, path: &str) -> Result<(), AuthError> {
    send_node_request(state, path, |access, url| {
        state.http.delete(url).bearer_auth(access)
    })
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_update_node(
    state: State<'_, AuthClient>,
    node_id: Uuid,
    display_name: Option<String>,
    preferred: Option<bool>,
    max_concurrent_jobs: Option<i64>,
) -> Result<(), AuthError> {
    let body = json!({
        "display_name": display_name,
        "preferred": preferred,
        "max_concurrent_jobs": max_concurrent_jobs,
    });
    send_node_request(
        &state,
        &format!("v1/admin/storage/nodes/{node_id}"),
        |access, url| {
            state
                .http
                .put(url)
                .json(&body)
                .bearer_auth(access)
        },
    )
    .await
}

#[tauri::command]
pub(crate) async fn storage_admin_delete_object(
    state: State<'_, AuthClient>,
    node_id: Uuid,
    object_key: String,
    size_bytes: i64,
    references: i64,
) -> Result<Value, AuthError> {
    post(
        &state,
        "v1/admin/storage/objects/delete",
        json!({
            "node_id": node_id,
            "object_key": object_key,
            "size_bytes": size_bytes,
            "references": references,
        }),
    )
    .await
}
