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
    artist: Option<String>,
    offset: Option<u16>,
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
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("title", query);
        if let Some(artist) = artist.as_deref() {
            if artist.trim().is_empty()
                || artist.chars().count() > 200
                || artist.chars().any(char::is_control)
            {
                return Err(AuthError::ValidationFailed);
            }
            pairs.append_pair("artist", artist);
        } else {
            pairs.append_pair("scope", scope);
        }
        if let Some(offset) = offset {
            pairs.append_pair("offset", &offset.to_string());
        }
    }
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

#[tauri::command]
pub(crate) async fn discovery_import_recording(
    state: State<'_, AuthClient>,
    provider_id: String,
) -> Result<Recording, AuthError> {
    if !(1..=20).contains(&provider_id.len())
        || provider_id.starts_with('0')
        || !provider_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AuthError::ValidationFailed);
    }
    let (origin, account, device, access) = credentials(&state).await?;
    let url = endpoint(
        &origin,
        &format!("v1/catalog/discovery/recordings/{provider_id}/import"),
    )?;
    let recording =
        send_json_bounded(state.http.post(url).bearer_auth(access.as_str()), 64 * 1024).await?;
    verify_profile(&state, &origin, account, device).await?;
    Ok(recording)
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
    local_only: Option<bool>,
) -> Result<Value, AuthError> {
    let scope = match request.scope.as_deref() {
        None | Some("all") => "all",
        Some("artist") => "artist",
        Some("release") => "release",
        Some("recording") => "recording",
        Some("recording_aliases") => "recording_aliases",
        _ => "invalid",
    };
    if local_only == Some(true) {
        return discover(&state, request, false, scope, true).await;
    }
    let started = std::time::Instant::now();
    let debug = std::env::var("MEOWWAVE_METADATA_DEBUG")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on"));
    if debug {
        eprintln!("meowwave: metadata scope={scope} stage=start");
    }
    let result = discover(&state, request, debug, scope, false).await;
    if let Err(error) = &result {
        eprintln!(
            "meowwave: metadata scope={scope} stage=failed code={} elapsed_ms={}",
            crate::downloads::error_code(error),
            started.elapsed().as_millis()
        );
    } else if debug {
        eprintln!(
            "meowwave: metadata scope={scope} stage=complete elapsed_ms={}",
            started.elapsed().as_millis()
        );
    }
    result
}

async fn discover(
    state: &AuthClient,
    request: DiscoveryRequest,
    debug: bool,
    kind: &str,
    local_only: bool,
) -> Result<Value, AuthError> {
    let (origin, account, device, access) = credentials(state).await?;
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
    if local_only {
        if kind != "release" {
            return Err(AuthError::ValidationFailed);
        }
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| {
                session.origin == origin && session.user.id == account && session.device == device
            })
            .ok_or(AuthError::AuthSessionExpired)?;
        let payload = super::release_pages::read_payload(state, session, &url)
            .await?
            .ok_or(AuthError::ServerUnreachable)?;
        return serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable);
    }
    let result: Value = send_json_bounded(
        state.http.get(url.clone()).bearer_auth(access.as_str()),
        2 * 1024 * 1024,
    )
    .await?;
    if debug {
        eprintln!("meowwave: metadata scope={kind} stage=http_response");
    }
    verify_profile(state, &origin, account, device).await?;
    let scope = super::external::ProfileScope {
        path: crate::auth::sync_snapshot::profile_path(&state.data_root, &origin, account),
        device,
    };
    // Optional presentation recovery must not prevent metadata search.
    let _ = super::display_metadata::recover_search(&scope, state, &result).await;
    if kind == "release" && result.get("partial").and_then(Value::as_bool) == Some(false) {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| {
                session.origin == origin && session.user.id == account && session.device == device
            })
            .ok_or(AuthError::AuthSessionExpired)?;
        super::release_pages::store_payload(state, session, &url, &result.to_string()).await;
    }
    Ok(result)
}

#[cfg(windows)]
#[derive(Deserialize)]
pub(crate) struct PlaybackAlias {
    pub(crate) artist: String,
    pub(crate) title: String,
}

#[cfg(windows)]
pub(crate) async fn playback_aliases(
    state: &AuthClient,
    target: &super::external::PlaybackSearch,
) -> Result<Vec<PlaybackAlias>, AuthError> {
    let Some(id) = target.discovery_id.as_ref().filter(|id| {
        (1..=20).contains(&id.len())
            && !id.starts_with('0')
            && id.bytes().all(|byte| byte.is_ascii_digit())
    }) else {
        return Ok(Vec::new());
    };
    if super::external::profile_scope(state).await? != target.scope {
        return Err(AuthError::AuthSessionExpired);
    }
    let result = discover(
        state,
        DiscoveryRequest {
            q: None,
            scope: Some("recording_aliases".into()),
            id: Some(id.clone()),
            offset: Some(0),
        },
        false,
        "recording_aliases",
        false,
    )
    .await?;
    if super::external::profile_scope(state).await? != target.scope {
        return Err(AuthError::AuthSessionExpired);
    }
    let aliases = result
        .get("tracks")
        .and_then(Value::as_array)
        .and_then(|tracks| {
            tracks.iter().find(|row| {
                row.get("id").and_then(Value::as_str) == Some(id.as_str())
                    && row
                        .get("duration_ms")
                        .and_then(Value::as_u64)
                        .is_some_and(|duration| {
                            meowwave_native_music::matching::duration_matches(
                                target.duration_ms,
                                duration,
                            )
                        })
            })
        })
        .and_then(|row| row.get("search_aliases"))
        .cloned()
        .unwrap_or(Value::Null);
    let aliases = serde_json::from_value::<Vec<PlaybackAlias>>(aliases).unwrap_or_default();
    Ok(aliases
        .into_iter()
        .filter(|alias| {
            (1..=128).contains(&alias.artist.chars().count())
                && (1..=300).contains(&alias.title.chars().count())
                && !alias.artist.chars().any(char::is_control)
                && !alias.title.chars().any(char::is_control)
        })
        .take(6)
        .collect())
}
