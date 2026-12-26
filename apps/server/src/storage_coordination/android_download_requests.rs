//! Device-local ordered download preferences cannot grant direct provider access.
use super::{download_requests, download_status, StorageState, PRIORITY_MANUAL_DOWNLOAD};
use crate::{
    auth::{local_peer, require_active, ActiveAccount, AuthFailure},
    operations::respond,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, DefaultBodyLimit, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use meowwave_native_music::{
    provider_registry::{
        central::{SourceOperation, SourceSurface},
        Capability, Platform,
    },
    MusicProvider,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use std::{collections::BTreeSet, net::SocketAddr, sync::Arc};
use uuid::Uuid;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route(
            "/v1/storage/download-requests/{recording_id}",
            post(request).layer(DefaultBodyLimit::max(2048)),
        )
        .route("/v1/storage/download-source-policy", get(policy))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    operation_id: Uuid,
    source_preferences: Option<Vec<MusicProvider>>,
}

fn valid(preferences: &[MusicProvider]) -> bool {
    let mut seen = BTreeSet::new();
    preferences.len() <= 7
        && preferences.iter().all(|provider| {
            seen.insert(*provider)
                && provider
                    .definition()
                    .supports(Platform::Storage, Capability::Download)
        })
}

async fn require_android(
    db: &mut SqliteConnection,
    headers: &HeaderMap,
) -> Result<ActiveAccount, AuthFailure> {
    let account = require_active(&mut *db, headers).await?;
    let android: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM devices WHERE id=? AND user_id=? AND platform='android' AND revoked_at IS NULL)")
        .bind(&account.device_id).bind(&account.user_id).fetch_one(db).await?;
    if !android {
        return Err(AuthFailure::Forbidden);
    }
    Ok(account)
}

async fn admit(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: Uuid,
    input: Input,
) -> Result<Value, AuthFailure> {
    if input
        .source_preferences
        .as_deref()
        .is_some_and(|p| !valid(p))
    {
        return Err(AuthFailure::Validation);
    }
    let original = recording.to_string();
    let canonical = download_requests::canonical_recording(db, &original).await?;
    let preferences = input
        .source_preferences
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| AuthFailure::Validation)?;
    let digest: String = Sha256::digest(
        serde_json::to_vec(&(original, &preferences)).map_err(|_| AuthFailure::Validation)?,
    )
    .iter()
    .map(|value| format!("{value:02x}"))
    .collect();
    let previous: Option<String> = sqlx::query_scalar("SELECT request_digest FROM android_download_requests WHERE user_id=? AND device_id=? AND op_id=?")
        .bind(&account.user_id).bind(&account.device_id).bind(input.operation_id.to_string()).fetch_optional(&mut *db).await?;
    if let Some(previous) = previous {
        if previous != digest {
            return Err(AuthFailure::SyncConflict);
        }
    } else {
        // Never allow an unrelated operation ID to be rebound to a recording.
        let conflict: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM storage_download_operations WHERE user_id=? AND device_id=? AND op_id=?)")
            .bind(&account.user_id).bind(&account.device_id).bind(input.operation_id.to_string()).fetch_one(&mut *db).await?;
        if conflict {
            return Err(AuthFailure::SyncConflict);
        }
        download_requests::request_preferred(
            db,
            account,
            &canonical,
            None,
            PRIORITY_MANUAL_DOWNLOAD,
            preferences.as_deref(),
        )
        .await?;
        download_status::remember(db, account, input.operation_id, &canonical).await?;
        sqlx::query("INSERT INTO android_download_requests VALUES(?,?,?,?)")
            .bind(&account.user_id)
            .bind(&account.device_id)
            .bind(input.operation_id.to_string())
            .bind(digest)
            .execute(&mut *db)
            .await?;
    }
    let job: Option<(String, Option<String>)> = sqlx::query_as("SELECT status,source_preferences FROM storage_jobs WHERE recording_id=? AND kind IN ('resolve','audio') AND quality_profile='original' AND status IN ('queued','retry','running') ORDER BY created_at,id LIMIT 1")
        .bind(&canonical).fetch_optional(db).await?;
    let (status, preferences) = job.map_or((None, None), |(state, p)| (Some(state), p));
    let source_preferences: Option<Vec<MusicProvider>> = preferences
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok(json!({"accepted":true,"status":status,"source_preferences":source_preferences}))
}

async fn request(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_android(&mut tx, &headers).await?;
    let result = admit(&mut tx, &account, recording, input).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

async fn policy(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_android(&mut tx, &headers).await?;
    let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Storage).await?;
    let rules: Vec<_> = policy
        .rules
        .into_iter()
        .filter(|rule| rule.operation == SourceOperation::Download)
        .collect();
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({"version":policy.version,"rules":rules})),
    ))
}
