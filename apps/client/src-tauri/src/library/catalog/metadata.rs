use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::auth::api::send_json_bounded;

pub(super) async fn credentials(
    state: &AuthClient,
) -> Result<(Url, Uuid, Uuid, zeroize::Zeroizing<String>), AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    Ok((
        session.origin.clone(),
        session.user.id,
        session.device,
        session.access.clone(),
    ))
}

pub(super) async fn verify_profile(
    state: &AuthClient,
    origin: &Url,
    account: Uuid,
    device: Uuid,
) -> Result<(), AuthError> {
    let current = state.lock_session().await;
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

#[tauri::command]
pub(crate) async fn import_metadata_lookup(
    state: State<'_, AuthClient>,
    provider: Option<String>,
    title: Option<String>,
    artist: Option<String>,
) -> Result<Value, AuthError> {
    let mut profile = {
        let current = state.lock_session().await;
        crate::auth::api::ReadProfile::new(current.as_ref().ok_or(AuthError::AuthSessionExpired)?)
    };
    let path = match (provider.as_deref(), title.as_deref(), artist.as_deref()) {
        (None, None, None) => "v1/catalog/import-metadata".to_owned(),
        (
            Some(
                source @ ("musicbrainz" | "deezer" | "bandcamp" | "netease" | "monochrome"
                | "khinsider"),
            ),
            Some(_),
            Some(_),
        ) => format!("v1/catalog/import-metadata/{source}"),
        _ => return Err(AuthError::ValidationFailed),
    };
    let ticket = state.collection_reads.start(None)?;
    profile
        .request_sync_read(
            &state,
            &path,
            2 * 1024 * 1024,
            |mut url| {
                if let (Some(title), Some(artist)) = (&title, &artist) {
                    url.query_pairs_mut()
                        .extend_pairs([("title", title), ("artist", artist)]);
                }
                state.http.get(url)
            },
            &ticket,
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
    collection_import: Option<bool>,
) -> Result<Release, AuthError> {
    let (origin, account, device, access) = credentials(&state).await?;
    let mut url = endpoint(
        &origin,
        &format!("v1/catalog/metadata/releases/{mbid}/import"),
    )?;
    if collection_import == Some(true) {
        url.query_pairs_mut()
            .append_pair("collection_import", "true");
    }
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

pub(super) fn provider_recording_path(id: &str) -> String {
    let segment: String = url::form_urlencoded::byte_serialize(id.as_bytes()).collect();
    format!("v1/catalog/discovery/recordings/{segment}/import")
}

#[tauri::command]
pub(crate) async fn discovery_import_recording(
    state: State<'_, AuthClient>,
    provider_id: String,
    collection_import: Option<bool>,
) -> Result<Recording, AuthError> {
    if !meowwave_native_music::discovery_id::Entity::Track.valid(&provider_id) {
        return Err(AuthError::ValidationFailed);
    }
    let (origin, account, device, access) = credentials(&state).await?;
    let mut url = endpoint(&origin, &provider_recording_path(&provider_id))?;
    if collection_import == Some(true) {
        url.query_pairs_mut()
            .append_pair("collection_import", "true");
    }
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
    request_id: Option<uuid::Uuid>,
) -> Result<Value, AuthError> {
    let ticket = state.collection_reads.start(request_id)?;
    let scope = match request.scope.as_deref() {
        None | Some("all") => "all",
        Some("artist") => "artist",
        Some("release") => "release",
        Some("recording") => "recording",
        Some("recording_aliases") => "recording_aliases",
        _ => "invalid",
    };
    if local_only == Some(true) {
        return discover(&state, request, false, scope, true, &ticket).await;
    }
    let started = std::time::Instant::now();
    let debug = std::env::var("MEOWWAVE_METADATA_DEBUG")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on"));
    if debug {
        eprintln!("meowwave: metadata scope={scope} stage=start");
    }
    let result = discover(&state, request, debug, scope, false, &ticket).await;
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
    ticket: &crate::auth::collection_reads::ReadTicket<'_>,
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
        if let Some(id) = request.id.as_ref() {
            pairs.append_pair("id", id);
        }
        if let Some(offset) = request.offset {
            pairs.append_pair("offset", &offset.to_string());
        }
    }
    if local_only {
        if kind != "release" {
            return Err(AuthError::ValidationFailed);
        }
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|session| {
                session.origin == origin && session.user.id == account && session.device == device
            })
            .ok_or(AuthError::AuthSessionExpired)?;
        let payload = super::release_pages::read_payload(state, session, &url)
            .await?
            .ok_or(AuthError::ServerUnreachable)?;
        let mut cached: Value =
            serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
        if let Some(fields) = cached.as_object_mut() {
            fields.remove("verified_release_recording_pairs");
        }
        return Ok(cached);
    }
    let mut call = state.http.get(url.clone()).bearer_auth(access.as_str());
    if matches!(kind, "all" | "artist" | "release") {
        // Provider search and bounded artist-identity verification can run
        // in sequence. Keep the transport cancelable by the collection ticket.
        call = call.timeout(std::time::Duration::from_secs(40));
    }
    let result: Value = ticket
        .http(send_json_bounded(call, 2 * 1024 * 1024))
        .await?;
    if debug {
        eprintln!("meowwave: metadata scope={kind} stage=http_response");
    }
    verify_profile(state, &origin, account, device).await?;
    let scope = crate::library::local_profile::ProfileScope {
        path: crate::library::profile_db::profile_path(&state.data_root, &origin, account)?,
        device,
    };
    ticket.check()?;
    // Optional presentation recovery must not prevent metadata search.
    let _ = super::display_metadata::recover_search(&scope, state, &result).await;
    if kind == "release" && result.get("partial").and_then(Value::as_bool) == Some(false) {
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|session| {
                session.origin == origin && session.user.id == account && session.device == device
            })
            .ok_or(AuthError::AuthSessionExpired)?;
        let mut cached = result.clone();
        if let Some(fields) = cached.as_object_mut() {
            fields.remove("verified_release_recording_pairs");
        }
        super::release_pages::store_payload(state, session, &url, &cached.to_string()).await;
    }
    Ok(result)
}
