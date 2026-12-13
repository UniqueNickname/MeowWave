use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::auth::api::send_json_bounded;

async fn credentials(
    state: &AuthClient,
) -> Result<(Url, Uuid, Uuid, zeroize::Zeroizing<String>), AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    Ok((
        session.origin.clone(),
        session.user.id,
        session.device,
        session.access.clone(),
    ))
}

async fn verify_profile(
    state: &AuthClient,
    origin: &Url,
    account: Uuid,
    device: Uuid,
) -> Result<(), AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    if &session.origin != origin || session.user.id != account || session.device != device {
        return Err(AuthError::AuthSessionExpired);
    }
    Ok(())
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
    let (origin, account, device, access) = credentials(&state).await?;
    let mut url = endpoint(&origin, "v1/catalog/metadata/recordings")?;
    let scope = match filter {
        None => "all",
        Some(CatalogFilter::Recording) => "recording",
        Some(CatalogFilter::Artist) => "artist",
        Some(CatalogFilter::Release) => "release",
    };
    url.query_pairs_mut()
        .append_pair("title", query)
        .append_pair("scope", scope);
    let result =
        send_json_bounded(state.http.get(url).bearer_auth(access.as_str()), 512 * 1024).await?;
    verify_profile(&state, &origin, account, device).await?;
    Ok(result)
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
    let (origin, account, device, access) = credentials(&state).await?;
    let url = endpoint(
        &origin,
        &format!("v1/catalog/metadata/releases/{mbid}/import"),
    )?;
    let imported: Imported =
        send_json_bounded(state.http.post(url).bearer_auth(access.as_str()), 64 * 1024).await?;
    verify_profile(&state, &origin, account, device).await?;
    let url = endpoint(
        &origin,
        &format!("v1/catalog/releases/{}", imported.release_id),
    )?;
    let release =
        send_json_bounded(state.http.get(url).bearer_auth(access.as_str()), 64 * 1024).await?;
    verify_profile(&state, &origin, account, device).await?;
    Ok(release)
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
    let (origin, account, device, access) = credentials(&state).await?;
    let mut url = endpoint(&origin, "v1/catalog/discovery")?;
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(q) = request.q {
            pairs.append_pair("q", &q);
        }
        if let Some(scope) = request.scope {
            pairs.append_pair("scope", &scope);
        }
        if let Some(id) = request.id {
            pairs.append_pair("id", &id);
        }
        if let Some(offset) = request.offset {
            pairs.append_pair("offset", &offset.to_string());
        }
    }
    let result = send_json_bounded(
        state.http.get(url).bearer_auth(access.as_str()),
        2 * 1024 * 1024,
    )
    .await?;
    verify_profile(&state, &origin, account, device).await?;
    let scope = super::external::ProfileScope {
        path: crate::auth::sync_snapshot::profile_path(&state.data_root, &origin, account),
        device,
    };
    // Optional presentation recovery must not prevent metadata search.
    let _ = super::display_metadata::recover_search(&scope, &state, &result).await;
    Ok(result)
}
