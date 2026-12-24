use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;

use super::{api::ReadProfile, AuthClient, AuthError};

#[cfg(any(windows, test))]
pub(crate) mod logs;

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportInput {
    source: String,
    items: Vec<Value>,
}

#[tauri::command]
pub(crate) async fn import_preview(
    state: State<'_, AuthClient>,
    input: ImportInput,
) -> Result<Value, AuthError> {
    if input.items.is_empty() || input.items.len() > 1000 {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.lock_session().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let body = json!({"source":input.source,"items":input.items});
    profile
        .request(&state, "v1/me/imports/preview", LIMIT, |url| {
            state.http.post(url).json(&body)
        })
        .await
}

/// One checkpointed metadata-only step for Yandex, playlist files or local audio.
/// Keep the existing IPC/HTTP names compatible with saved Yandex jobs.
#[tauri::command]
pub(crate) async fn import_yandex_analyze(
    state: State<'_, AuthClient>,
    input: Value,
) -> Result<Value, AuthError> {
    let current = state.lock_session().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    profile
        .request(
            &state,
            "v1/catalog/import/yandex/analyze",
            128 * 1024,
            |url| {
                state
                    .http
                    .post(url)
                    .json(&input)
                    .timeout(std::time::Duration::from_secs(300))
            },
        )
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfirmInput {
    preview_id: Uuid,
    operation_id: Uuid,
    playlist_id: Uuid,
    title: String,
    resolutions: Vec<Value>,
    skip: Vec<String>,
    also_like: bool,
    #[serde(default)]
    retry_yandex: bool,
}

#[tauri::command]
pub(crate) async fn import_confirm(
    state: State<'_, AuthClient>,
    input: ConfirmInput,
) -> Result<Value, AuthError> {
    if input.title.trim().is_empty()
        || input.title.chars().count() > 200
        || input.resolutions.len() > 1000
        || input.skip.len() > 1000
    {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.lock_session().await;
    let mut profile = ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?);
    drop(current);
    let path = format!("v1/me/imports/preview/{}", input.preview_id);
    let retry_lines: std::collections::HashSet<String> = input
        .resolutions
        .iter()
        .filter_map(|resolution| resolution["line_id"].as_str().map(str::to_owned))
        .collect();
    let body = if input.retry_yandex {
        json!({"resolutions":input.resolutions})
    } else {
        json!({"playlist":{"id":input.playlist_id,"title":input.title},
               "resolutions":input.resolutions,"skip":input.skip})
    };
    let action = if input.retry_yandex {
        "retry-yandex"
    } else {
        "confirm"
    };
    let mut result: Value = profile
        .request(&state, &format!("{path}/{action}"), LIMIT, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", input.operation_id.to_string())
                .json(&body)
        })
        .await?;
    if input.also_like {
        let mut failed = Vec::new();
        let items = result["imported"]
            .as_array()
            .ok_or(AuthError::UnexpectedResponse)?;
        for item in items {
            if input.retry_yandex
                && item["line_id"]
                    .as_str()
                    .is_none_or(|line| !retry_lines.contains(line))
            {
                continue;
            }
            let id = item["recording_id"]
                .as_str()
                .ok_or(AuthError::UnexpectedResponse)?;
            let id = Uuid::parse_str(id).map_err(|_| AuthError::UnexpectedResponse)?;
            let key = Uuid::new_v5(&input.operation_id, id.as_bytes());
            let liked: Result<Value, AuthError> = profile
                .request(&state, &format!("v1/me/likes/{id}"), 64 * 1024, |url| {
                    state
                        .http
                        .put(url)
                        .header("Idempotency-Key", key.to_string())
                        .json(&json!({"active":true,"base_version":0}))
                })
                .await;
            if liked.is_err() {
                failed.push(id);
            }
        }
        result["like_failed"] = json!(failed);
    }
    Ok(result)
}

const JOBS_LIMIT: usize = 16 * 1024 * 1024;

/// Durable, device/profile-local import checkpoints. No source credentials.
#[tauri::command]
pub(crate) async fn import_jobs(
    state: State<'_, AuthClient>,
    scope: Option<Uuid>,
    jobs: Option<Value>,
) -> Result<Value, AuthError> {
    let mut profile = super::local_profile::LocalProfile::open(&state, None).await?;
    let actual = profile.scope.import_scope();
    let device = profile.scope.device.to_string();
    if let Some(jobs) = jobs {
        if scope != Some(actual) {
            return Err(AuthError::AuthSessionExpired);
        }
        let rows = jobs.as_array().ok_or(AuthError::ValidationFailed)?;
        if rows.len() > 8 {
            return Err(AuthError::ValidationFailed);
        }
        #[cfg(windows)]
        let payload = {
            let mut checkpoint = jobs.clone();
            logs::compact_history(&mut checkpoint);
            let mut payload =
                serde_json::to_string(&checkpoint).map_err(|_| AuthError::ValidationFailed)?;
            if payload.len() > JOBS_LIMIT {
                // Diagnostic summaries must never exceed the original checkpoint budget.
                logs::strip_history(&mut checkpoint);
                payload =
                    serde_json::to_string(&checkpoint).map_err(|_| AuthError::ValidationFailed)?;
            }
            payload
        };
        #[cfg(not(windows))]
        let payload = serde_json::to_string(&jobs).map_err(|_| AuthError::ValidationFailed)?;
        if payload.len() > JOBS_LIMIT {
            return Err(AuthError::ValidationFailed);
        }
        sqlx::query(
            "INSERT INTO import_jobs_state(device_id,payload) VALUES (?,?)
             ON CONFLICT(device_id) DO UPDATE SET payload=excluded.payload",
        )
        .bind(device)
        .bind(payload)
        .execute(&mut profile.database)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        return Ok(log_result(&profile, &jobs, json!({"scope": actual})));
    }
    let payload: Option<String> =
        sqlx::query_scalar("SELECT payload FROM import_jobs_state WHERE device_id=?")
            .bind(device)
            .fetch_optional(&mut profile.database)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut jobs = match payload {
        Some(payload) => serde_json::from_str::<Value>(&payload)
            .map_err(|_| AuthError::SyncStorageUnavailable)?,
        None => json!([]),
    };
    #[cfg(windows)]
    if let Some(root) = log_directory(&profile) {
        logs::restore_history(&root, &mut jobs);
    }
    #[cfg(not(windows))]
    let _ = &mut jobs;
    Ok(log_result(
        &profile,
        &jobs,
        json!({"scope": actual, "jobs": jobs}),
    ))
}

#[cfg(windows)]
fn log_directory(profile: &super::local_profile::LocalProfile<'_>) -> Option<std::path::PathBuf> {
    logs::directory(
        &profile.path,
        profile.scope.device,
        meowwave_native_music::search_trace::enabled(),
    )
}

// Logging is best-effort: a failure must never prevent importing or saving checkpoints.
fn log_result(
    profile: &super::local_profile::LocalProfile<'_>,
    jobs: &Value,
    mut result: Value,
) -> Value {
    #[cfg(windows)]
    if let Some(root) = log_directory(profile) {
        result["log_directory"] = json!(root.to_string_lossy());
        result["log_failed"] = json!(logs::write(
            &root,
            jobs.as_array().map(Vec::as_slice).unwrap_or_default()
        )
        .is_err());
    }
    #[cfg(not(windows))]
    let _ = (profile, jobs, &mut result);
    result
}
