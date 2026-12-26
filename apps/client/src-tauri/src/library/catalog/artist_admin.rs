//! Fixed routes for artist editing and its public, profile-scoped read cache.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;

use super::{endpoint, release_pages, AuthClient, AuthError};

const LIMIT: usize = 64 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArtistInput {
    name: String,
    country: Option<String>,
    display_name: Option<String>,
    biography: Option<String>,
    language: Option<String>,
    aliases: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ArtistAdminRequest {
    Read {
        id: Uuid,
    },
    Duplicates {
        name: String,
        except: Option<Uuid>,
    },
    Create {
        artist: ArtistInput,
        request_id: Uuid,
    },
    Update {
        id: Uuid,
        expected_revision: String,
        artist: ArtistInput,
        request_id: Uuid,
    },
    PreviewArchive {
        id: Uuid,
        expected_revision: String,
    },
    ValidateArchive {
        plan_id: Uuid,
    },
    PreviewExactLink {
        id: Uuid,
        candidate_id: String,
    },
    ConfirmExactLink {
        id: Uuid,
        candidate_id: String,
        expected_discovery_ids: Vec<String>,
        request_id: Uuid,
    },
    Archive {
        plan_id: Uuid,
        request_id: Uuid,
    },
}

#[tauri::command]
pub(crate) async fn catalog_artist_admin(
    state: State<'_, AuthClient>,
    request: ArtistAdminRequest,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let (path, body, key) = match request {
        ArtistAdminRequest::Read { id } => (
            format!("v1/admin/catalog-mutations/artist/{id}"),
            None,
            None,
        ),
        ArtistAdminRequest::Duplicates { name, except } => (
            "v1/admin/catalog-mutations/artist-preview".into(),
            Some(json!({"name":name,"except":except})),
            None,
        ),
        ArtistAdminRequest::Create { artist, request_id } => (
            "v1/admin/catalog-mutations".into(),
            Some(json!({"operation":"create","entity":entity(artist)?})),
            Some(request_id),
        ),
        ArtistAdminRequest::Update {
            id,
            expected_revision,
            artist,
            request_id,
        } => (
            "v1/admin/catalog-mutations".into(),
            Some(
                json!({"operation":"update","id":id,"expected_revision":expected_revision,"entity":entity(artist)?}),
            ),
            Some(request_id),
        ),
        ArtistAdminRequest::PreviewArchive {
            id,
            expected_revision,
        } => (
            "v1/admin/catalog-mutations/archive-preview".into(),
            Some(json!({"kind":"artist","id":id,"expected_revision":expected_revision})),
            None,
        ),
        ArtistAdminRequest::ValidateArchive { plan_id } => (
            format!("v1/admin/catalog-mutations/archive-plans/{plan_id}/validate"),
            Some(Value::Null),
            None,
        ),
        ArtistAdminRequest::PreviewExactLink { id, candidate_id } => (
            format!("v1/admin/exact-artist-links/{id}/preview"),
            Some(json!({"candidate_id":candidate_id})),
            None,
        ),
        ArtistAdminRequest::ConfirmExactLink {
            id,
            candidate_id,
            expected_discovery_ids,
            request_id,
        } => (
            format!("v1/admin/exact-artist-links/{id}"),
            Some(
                json!({"candidate_id":candidate_id,"expected_discovery_ids":expected_discovery_ids}),
            ),
            Some(request_id),
        ),
        ArtistAdminRequest::Archive {
            plan_id,
            request_id,
        } => (
            "v1/admin/catalog-mutations".into(),
            Some(json!({"operation":"deactivate","plan_id":plan_id})),
            Some(request_id),
        ),
    };
    session
        .request_json(&state, &path, LIMIT, |url| {
            let request = match &body {
                None => state.http.get(url),
                Some(Value::Null) => state.http.post(url),
                Some(body) => state.http.post(url).json(body),
            };
            match key {
                Some(id) => request.header("Idempotency-Key", id.to_string()),
                None => request,
            }
        })
        .await
}

fn entity(artist: ArtistInput) -> Result<Value, AuthError> {
    let mut entity = serde_json::to_value(artist).map_err(|_| AuthError::ValidationFailed)?;
    entity["kind"] = json!("artist");
    Ok(entity)
}

#[tauri::command]
pub(crate) async fn catalog_artist_profile(
    state: State<'_, AuthClient>,
    id: Uuid,
    local_only: Option<bool>,
    require_fresh: Option<bool>,
) -> Result<Value, AuthError> {
    if local_only == Some(true) && require_fresh == Some(true) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let path = format!("v1/catalog/artists/{id}");
    let url = endpoint(&session.origin, &path)?;
    let failure = if local_only == Some(true) {
        AuthError::ServerUnreachable
    } else {
        match session
            .request_json::<Value>(&state, &path, LIMIT, |url| state.http.get(url))
            .await
        {
            Ok(profile) => {
                if let Ok(payload) = serde_json::to_string(&profile) {
                    release_pages::store_payload(&state, session, &url, &payload).await;
                }
                return Ok(profile);
            }
            Err(error) if error.permits_offline_fallback() && require_fresh != Some(true) => error,
            Err(error) => return Err(error),
        }
    };
    let cached = release_pages::read_payload(&state, session, &url)
        .await?
        .ok_or(failure)?;
    serde_json::from_str(&cached).map_err(|_| AuthError::SyncStorageUnavailable)
}
