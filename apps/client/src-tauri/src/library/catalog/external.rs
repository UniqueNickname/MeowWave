use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::{
    super::profile_db::open_offline_database, attach_local_info, AuthClient, AuthError,
    CatalogEntry, Recording,
};
use crate::music::MusicProvider;

pub(crate) mod discovery_state;
use discovery_state::discovery_recording_id;

#[derive(Clone, Deserialize, Serialize)]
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
    let mut current = state.lock_session().await;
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
        || external_keys.iter().any(|key| !provider.valid_id(key))
    {
        return Err(AuthError::ValidationFailed);
    }
    let provider = provider.as_str();
    let keys = external_keys.join(",");
    let mut current = state.lock_session().await;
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

// Resolve only exact local identities. No provider search or network access.
#[tauri::command]
pub(crate) async fn player_recording(
    state: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    source: Option<SourceInput>,
    discovery_id: Option<String>,
) -> Result<Option<Recording>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    let id = if let Some(id) = recording_id {
        id.to_string()
    } else if let Some(source) = source {
        if !source.provider.valid_id(&source.external_key) {
            return Err(AuthError::ValidationFailed);
        }
        let id: Option<String> = sqlx::query_scalar(
            "SELECT recording_id FROM provider_observations
             WHERE device_id=? AND provider=? AND external_key=? AND recording_id IS NOT NULL",
        )
        .bind(session.device.to_string())
        .bind(source.provider.as_str())
        .bind(source.external_key)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let Some(id) = id else {
            return Ok(None);
        };
        id
    } else if let Some(discovery_id) = discovery_id {
        let Some(id) = discovery_recording_id(&mut db, session.device, &discovery_id).await? else {
            return Ok(None);
        };
        id
    } else {
        return Ok(None);
    };
    let payload: Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
           SELECT ? UNION SELECT json_extract(r.payload,'$.recording_id')
           FROM cached_entities r JOIN linked l ON r.entity_id=l.id
           WHERE r.kind='recording_redirect'
         )
         SELECT c.payload FROM cached_entities c JOIN linked l ON c.entity_id=l.id
         WHERE c.kind='recording' AND NOT EXISTS (
           SELECT 1 FROM cached_entities r WHERE r.kind='recording_redirect' AND r.entity_id=l.id
         ) LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let payload = match payload {
        Some(payload) => payload,
        None => {
            match super::projection::observation_recording(&mut db, session.device, &id).await? {
                Some(payload) => payload,
                None => return Ok(None),
            }
        }
    };
    let recording = serde_json::from_str::<Recording>(&payload)
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut entries = [CatalogEntry::from(recording)];
    attach_local_info(&mut db, session.device, &mut entries)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let [entry] = entries;
    match entry {
        CatalogEntry::Recording { recording, .. } => Ok(Some(recording)),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod discovery_identity_tests;
