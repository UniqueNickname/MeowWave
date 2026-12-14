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

// A temporary audio file has no catalogue association. Keep its profile
// stable during native open without touching the profile's SQLite database.
pub(crate) struct ProfileLease<'a> {
    _session: tokio::sync::MutexGuard<'a, Option<super::super::Session>>,
}

pub(crate) async fn hold_profile_scope<'a>(
    state: &'a AuthClient,
    expected: &ProfileScope,
) -> Result<ProfileLease<'a>, AuthError> {
    let current = state.session.lock().await;
    let session = current
        .as_ref()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    if path != expected.path || session.device != expected.device {
        return Err(AuthError::AuthSessionExpired);
    }
    Ok(ProfileLease { _session: current })
}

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
    last_success_at: Option<i64>,
}

#[cfg(windows)]
#[derive(Deserialize)]
struct SourcePage {
    items: Vec<Source>,
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct ResolvedSource {
    pub(crate) recording: Uuid,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) source: SourceInput,
    pub(crate) scope: ProfileScope,
    pub(crate) registered: bool,
}

#[cfg(windows)]
pub(crate) struct PlaybackSearch {
    pub(crate) recording: Uuid,
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) duration_ms: u64,
    pub(crate) discovery_id: Option<String>,
    pub(crate) scope: ProfileScope,
}

#[cfg(windows)]
pub(crate) async fn manual_youtube_source(
    state: &AuthClient,
    recording: Uuid,
    id: &str,
) -> Result<ResolvedSource, AuthError> {
    if !MusicProvider::Youtube.valid_id(id) {
        return Err(AuthError::ValidationFailed);
    }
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
    Ok(ResolvedSource {
        recording: track.id,
        title: track.title,
        artist: track.artists.first().map(|artist| artist.name.clone()),
        duration_ms: track.duration_ms,
        source: SourceInput {
            provider: MusicProvider::Youtube,
            external_key: id.to_owned(),
        },
        scope,
        registered: false,
    })
}

#[cfg(windows)]
pub(crate) async fn load_playback_sources(
    state: &AuthClient,
    recording: Uuid,
) -> Result<(Vec<ResolvedSource>, Option<PlaybackSearch>), AuthError> {
    let mut current = state.session.lock().await;
    let session = current
        .as_mut()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    let scope = ProfileScope {
        path: profile_path(&state.data_root, &session.origin, session.user.id),
        device: session.device,
    };
    let remembered = super::verified_sources::read(&scope, recording).await;
    let path = format!("v1/catalog/recordings/{recording}");
    let track: Recording = match session
        .request_json(state, &path, 64 * 1024, |url| state.http.get(url))
        .await
    {
        Ok(track) => track,
        Err(error) => {
            return remembered.map(|source| (vec![source], None)).ok_or(error);
        }
    };
    let path = format!("v1/catalog/recordings/{}/sources", track.id);
    let page: SourcePage = match session
        .request_json(state, &path, 128 * 1024, |url| state.http.get(url))
        .await
    {
        Ok(page) => page,
        Err(error) => {
            let remembered = if track.id == recording {
                remembered
            } else {
                super::verified_sources::read(&scope, track.id).await
            };
            return remembered.map(|source| (vec![source], None)).ok_or(error);
        }
    };
    let search = track
        .artists
        .first()
        .zip(track.duration_ms)
        .filter(|_| {
            matches!(
                track.version_kind.as_str(),
                "unknown" | "master" | "original"
            )
        })
        .map(|(artist, duration_ms)| PlaybackSearch {
            recording: track.id,
            title: track.title.clone(),
            artist: artist.name.clone(),
            duration_ms,
            discovery_id: track
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.get("discovery_id"))
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            scope: scope.clone(),
        });
    let mut items = page.items;
    items.sort_by_key(|source| std::cmp::Reverse(source.last_success_at));
    let mut sources: Vec<ResolvedSource> = items
        .into_iter()
        .filter_map(|source| {
            let provider = MusicProvider::from_name(&source.provider)?;
            if !provider.valid_id(&source.external_key)
                || source.entitlement != "user_permission_required"
                || source.availability == "unavailable"
                || !matches!(source.capability.as_str(), "both" | "download")
            {
                return None;
            }
            Some(ResolvedSource {
                recording: track.id,
                title: track.title.clone(),
                artist: track.artists.first().map(|artist| artist.name.clone()),
                duration_ms: track.duration_ms,
                source: SourceInput {
                    provider,
                    external_key: source.external_key,
                },
                scope: scope.clone(),
                registered: true,
            })
        })
        .take(8)
        .collect();
    let local = if track.id == recording {
        remembered
    } else {
        super::verified_sources::read(&scope, track.id).await
    };
    if let Some(mut local) = local {
        sources.retain(|source| {
            let same = source.source.provider == local.source.provider
                && source.source.external_key == local.source.external_key;
            local.registered |= same;
            !same
        });
        sources.insert(0, local);
    }
    Ok((sources, search))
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

// Resolve all exact discovery identities to a single canonical recording.
// Never choose between conflicting recordings using their display metadata.
async fn discovery_recording_id(
    db: &mut sqlx::SqliteConnection,
    device: Uuid,
    discovery_id: &str,
) -> Result<Option<String>, AuthError> {
    if !(1..=20).contains(&discovery_id.len())
        || discovery_id.starts_with('0')
        || !discovery_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AuthError::ValidationFailed);
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE known(id) AS (
           SELECT entity_id FROM cached_entities WHERE kind='recording'
             AND json_extract(payload,'$.metadata.discovery_id')=?1
           UNION SELECT recording_id FROM provider_observations WHERE device_id=?2
             AND recording_id IS NOT NULL AND json_extract(display_metadata,'$.discovery_id')=?1
           UNION SELECT o.recording_id FROM provider_observations o
             JOIN discovery_source_hints h ON json_extract(h.payload,'$.provider')=o.provider
               AND json_extract(h.payload,'$.external_id')=o.external_key
             WHERE o.device_id=?2 AND o.recording_id IS NOT NULL
               AND json_extract(h.candidate_key,'$[0]')=?1
         ), linked(id) AS (
           SELECT id FROM known
           UNION SELECT json_extract(r.payload,'$.recording_id') FROM cached_entities r
             JOIN linked l ON r.entity_id=l.id WHERE r.kind='recording_redirect'
         )
         SELECT id FROM linked WHERE id IS NOT NULL AND NOT EXISTS (
           SELECT 1 FROM cached_entities r WHERE r.kind='recording_redirect' AND r.entity_id=linked.id
         ) LIMIT 2",
    )
    .bind(discovery_id)
    .bind(device.to_string())
    .fetch_all(db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(match ids.as_slice() {
        [id] if Uuid::parse_str(id).is_ok() => Some(id.clone()),
        _ => None,
    })
}

// Resolve only exact local identities. No provider search or network access.
#[tauri::command]
pub(crate) async fn player_recording(
    state: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    source: Option<SourceInput>,
    discovery_id: Option<String>,
) -> Result<Option<Recording>, AuthError> {
    let current = state.session.lock().await;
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
mod discovery_identity_tests {
    use super::*;

    #[tokio::test]
    async fn discovery_lookup_uses_exact_ids_and_rejects_ambiguous_recordings() {
        let root = tempfile::tempdir().unwrap();
        let mut db = crate::auth::sync_snapshot::open_database(&root.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let old = Uuid::new_v4().to_string();
        let canonical = Uuid::new_v4().to_string();
        for id in [&old, &canonical] {
            sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, ?)")
                .bind(id)
                .bind(
                    serde_json::json!({"id": id, "metadata": {"discovery_id": "123"}}).to_string(),
                )
                .execute(&mut db)
                .await
                .unwrap();
        }
        assert!(discovery_recording_id(&mut db, device, "123")
            .await
            .unwrap()
            .is_none());
        sqlx::query("INSERT INTO cached_entities VALUES ('recording_redirect', ?, 1, ?)")
            .bind(&old)
            .bind(serde_json::json!({"recording_id": canonical}).to_string())
            .execute(&mut db)
            .await
            .unwrap();
        assert_eq!(
            discovery_recording_id(&mut db, device, "123")
                .await
                .unwrap(),
            Some(canonical)
        );
        assert!(discovery_recording_id(&mut db, device, "124")
            .await
            .unwrap()
            .is_none());
    }
}
