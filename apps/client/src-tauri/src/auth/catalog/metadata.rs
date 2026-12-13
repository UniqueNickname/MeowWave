use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::auth::api::ReadProfile;

// The server may fetch several upstream pages (6s each) or wait for the
// MusicBrainz gate. Keep the short default for local/auth/sync requests.
const METADATA_TIMEOUT: Duration = Duration::from_secs(90);

async fn credentials(state: &AuthClient) -> Result<(ReadProfile, Uuid, Uuid), AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    Ok((ReadProfile::new(session), session.user.id, session.device))
}

// Metadata network operations must never hold the session mutex while the
// upstream provider is answering. Native audio open remains independent.
#[tauri::command]
pub(crate) async fn metadata_search(
    state: State<'_, AuthClient>,
    query: String,
    filter: Option<CatalogFilter>,
) -> Result<Value, AuthError> {
    let query = query.trim();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(AuthError::ValidationFailed);
    }
    let (mut profile, _, _) = credentials(&state).await?;
    let scope = match filter {
        None => "all",
        Some(CatalogFilter::Recording) => "recording",
        Some(CatalogFilter::Artist) => "artist",
        Some(CatalogFilter::Release) => "release",
    };
    profile
        .request(
            &state,
            "v1/catalog/metadata/recordings",
            512 * 1024,
            |mut url| {
                url.query_pairs_mut()
                    .append_pair("title", query)
                    .append_pair("scope", scope);
                state.http.get(url).timeout(METADATA_TIMEOUT)
            },
        )
        .await
}

#[derive(Deserialize)]
struct Imported {
    release_id: Uuid,
}

#[tauri::command]
pub(crate) async fn metadata_import_release(
    state: State<'_, AuthClient>,
    mbid: Uuid,
) -> Result<Release, AuthError> {
    let (mut profile, _, _) = credentials(&state).await?;
    let path = format!("v1/catalog/metadata/releases/{mbid}/import");
    let imported: Imported = profile
        .request(&state, &path, 64 * 1024, |url| {
            state.http.post(url).timeout(METADATA_TIMEOUT)
        })
        .await?;
    let path = format!("v1/catalog/releases/{}", imported.release_id);
    profile
        .request(&state, &path, 64 * 1024, |url| state.http.get(url))
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiscoveryRequest {
    q: Option<String>,
    scope: Option<String>,
    id: Option<String>,
    offset: Option<u32>,
}

#[tauri::command]
pub(crate) async fn catalog_discovery(
    state: State<'_, AuthClient>,
    request: DiscoveryRequest,
) -> Result<Value, AuthError> {
    discover(&state, request).await
}

async fn discover(state: &AuthClient, request: DiscoveryRequest) -> Result<Value, AuthError> {
    let (mut profile, account, device) = credentials(state).await?;
    let result = profile
        .request(state, "v1/catalog/discovery", 2 * 1024 * 1024, |mut url| {
            {
                let mut pairs = url.query_pairs_mut();
                if let Some(q) = &request.q {
                    pairs.append_pair("q", q);
                }
                if let Some(scope) = &request.scope {
                    pairs.append_pair("scope", scope);
                }
                if let Some(id) = &request.id {
                    pairs.append_pair("id", id);
                }
                if let Some(offset) = request.offset {
                    pairs.append_pair("offset", &offset.to_string());
                }
            }
            state.http.get(url).timeout(METADATA_TIMEOUT)
        })
        .await?;
    let scope = super::external::ProfileScope {
        path: crate::auth::sync_snapshot::profile_path(&state.data_root, &profile.origin, account),
        device,
    };
    // Optional presentation recovery must not prevent metadata search.
    let _ = super::display_metadata::recover_search(&scope, state, &result).await;
    Ok(result)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use axum::{
        http::StatusCode,
        response::IntoResponse,
        routing::{get, post},
        Json, Router,
    };
    use zeroize::Zeroizing;

    #[tokio::test]
    async fn discovery_refreshes_expired_access_without_dropping_profile() {
        let directory = tempfile::tempdir().unwrap();
        let account = Uuid::new_v4();
        let device = Uuid::new_v4();
        let user = serde_json::json!({
            "id": account, "username": "test", "role": "user", "status": "active", "version": 1
        });
        let reply = serde_json::json!({
            "user": user.clone(), "access_token": "a".repeat(43), "refresh_token": "b".repeat(43)
        });
        let app = Router::new()
            .route(
                "/v1/catalog/discovery",
                get(|headers: axum::http::HeaderMap| async move {
                    if headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|value| value.to_str().ok())
                        == Some("Bearer aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                    {
                        Json(serde_json::json!({"artists": [], "albums": [], "tracks": []}))
                            .into_response()
                    } else {
                        (
                            StatusCode::UNAUTHORIZED,
                            Json(serde_json::json!({"code": "AUTH_SESSION_EXPIRED"})),
                        )
                            .into_response()
                    }
                }),
            )
            .route("/v1/auth/refresh", post(move || async move { Json(reply) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        *state.session.lock().await = Some(Session {
            origin,
            device,
            access: Zeroizing::new("x".repeat(43)),
            refresh: Zeroizing::new("y".repeat(43)),
            pending_refresh: None,
            user: serde_json::from_value(user).unwrap(),
            offline: None,
        });
        let result = discover(
            &state,
            DiscoveryRequest {
                q: None,
                scope: Some("artist".into()),
                id: Some("123".into()),
                offset: Some(0),
            },
        )
        .await
        .unwrap();
        assert_eq!(result["artists"], serde_json::json!([]));
        let current = state.session.lock().await;
        assert_eq!(current.as_ref().unwrap().access.as_str(), "a".repeat(43));
        task.abort();
    }
}
