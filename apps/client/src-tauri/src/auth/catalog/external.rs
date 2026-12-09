use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::{
    super::sync_snapshot::{open_offline_database, profile_path},
    attach_local_info, AuthClient, AuthError, CatalogEntry, Recording,
};
use crate::music::MusicProvider;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ProfileScope {
    pub(crate) path: PathBuf,
    pub(crate) device: Uuid,
}

pub(crate) async fn profile_scope(state: &AuthClient) -> Result<ProfileScope, AuthError> {
    let current = state.session.lock().await;
    let session = current
        .as_ref()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    Ok(ProfileScope {
        path: profile_path(&state.data_root, &session.origin, session.user.id),
        device: session.device,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SourceInput {
    pub(crate) provider: MusicProvider,
    pub(crate) external_key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Publication {
    title: String,
    artists: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    version_kind: String,
    source: SourceInput,
}

#[tauri::command]
pub(crate) async fn publish_external_recording(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
    input: Publication,
) -> Result<Recording, AuthError> {
    let mut body = serde_json::to_value(input).map_err(|_| AuthError::ValidationFailed)?;
    body["provenance"] = serde_json::json!("manual");
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, "v1/catalog/recordings", 64 * 1024, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", operation_id.to_string())
                .json(&body)
        })
        .await
}

#[cfg(windows)]
#[derive(Deserialize)]
struct Source {
    provider: String,
    external_key: String,
    entitlement: String,
    availability: String,
    capability: String,
}

#[cfg(windows)]
#[derive(Deserialize)]
struct SourcePage {
    items: Vec<Source>,
}

#[cfg(windows)]
pub(crate) struct ResolvedSource {
    pub(crate) recording: Uuid,
    pub(crate) title: String,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) source: SourceInput,
    pub(crate) scope: ProfileScope,
}

#[cfg(windows)]
pub(crate) async fn resolve_source(
    state: &AuthClient,
    recording: Uuid,
) -> Result<Option<ResolvedSource>, AuthError> {
    let mut current = state.session.lock().await;
    let session = current
        .as_mut()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    let scope = ProfileScope {
        path: profile_path(&state.data_root, &session.origin, session.user.id),
        device: session.device,
    };
    let path = format!("v1/catalog/recordings/{recording}");
    let track: Recording = session
        .request_json(state, &path, 64 * 1024, |url| state.http.get(url))
        .await?;
    let path = format!("v1/catalog/recordings/{}/sources", track.id);
    let page: SourcePage = session
        .request_json(state, &path, 128 * 1024, |url| state.http.get(url))
        .await?;
    Ok(page.items.into_iter().find_map(|source| {
        if source.provider != "youtube"
            || source.entitlement != "user_permission_required"
            || source.availability == "unavailable"
            || !matches!(source.capability.as_str(), "both" | "download")
        {
            return None;
        }
        Some(ResolvedSource {
            recording: track.id,
            title: track.title.clone(),
            duration_ms: track.duration_ms,
            source: SourceInput {
                provider: MusicProvider::Youtube,
                external_key: source.external_key,
            },
            scope: scope.clone(),
        })
    }))
}

#[derive(Deserialize, Serialize)]
pub(crate) struct SourceMatch {
    external_key: String,
    recording: Recording,
}

#[derive(Deserialize)]
struct Matches {
    items: Vec<SourceMatch>,
}

#[tauri::command]
pub(crate) async fn lookup_music_sources(
    state: State<'_, AuthClient>,
    provider: MusicProvider,
    external_keys: Vec<String>,
) -> Result<Vec<SourceMatch>, AuthError> {
    if !(1..=50).contains(&external_keys.len())
        || external_keys.iter().any(|key| {
            key.len() != 11
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
    {
        return Err(AuthError::ValidationFailed);
    }
    let provider = match provider {
        MusicProvider::Youtube => "youtube",
    };
    let keys = external_keys.join(",");
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let matches: Matches = session
        .request_json(
            &state,
            "v1/catalog/sources/lookup",
            512 * 1024,
            |mut url| {
                url.query_pairs_mut()
                    .append_pair("provider", provider)
                    .append_pair("external_keys", &keys);
                state.http.get(url)
            },
        )
        .await?;
    if matches.items.len() > external_keys.len()
        || matches
            .items
            .iter()
            .any(|item| !external_keys.contains(&item.external_key))
    {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut database = open_offline_database(&state, session).await.ok();
    let mut items = Vec::with_capacity(matches.items.len());
    for item in matches.items {
        let mut entries = [CatalogEntry::from(item.recording)];
        if let Some(database) = &mut database {
            let _ = attach_local_info(database, session.device, &mut entries).await;
        }
        let [entry] = entries;
        if let CatalogEntry::Recording { recording, .. } = entry {
            items.push(SourceMatch {
                external_key: item.external_key,
                recording,
            });
        }
    }
    Ok(items)
}
