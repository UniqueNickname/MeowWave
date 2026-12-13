//! Profile-bound lyrics commands. Cached text is never sent to the server.
use serde::{Deserialize, Serialize};
use tauri::{command, State};
use uuid::Uuid;

use crate::auth::{lyrics_profile::LyricsProfile, AuthClient};

use super::{
    cache, lookup, provider::LyricsProvider, service::LyricsService, LyricsError, LyricsFormat,
    LyricsQuery, LyricsText,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeLyricsResponse {
    pub text: Option<LyricsText>,
    pub error: Option<LyricsError>,
    pub cached: bool,
}

#[command]
pub async fn lyrics_resolve(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    recording_id: Option<Uuid>,
    query: LyricsQuery,
) -> Result<NativeLyricsResponse, LyricsError> {
    Ok(match resolve(&auth, &service, recording_id, &query).await {
        Ok((text, cached)) => NativeLyricsResponse {
            text: Some(text),
            error: None,
            cached,
        },
        Err(LyricsError::LyricsNotFound) => NativeLyricsResponse {
            text: None,
            error: None,
            cached: false,
        },
        Err(error) => NativeLyricsResponse {
            text: None,
            error: Some(error),
            cached: false,
        },
    })
}

async fn resolve(
    auth: &AuthClient,
    service: &LyricsService,
    recording_id: Option<Uuid>,
    query: &LyricsQuery,
) -> Result<(LyricsText, bool), LyricsError> {
    let policy = service.adapter.policy();
    let profile = LyricsProfile::open(auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let scope = profile.scope.clone();
    drop(profile);
    // Recheck the cache after acquiring the single-flight gate. Playback and
    // library backfill must not fetch the same recording concurrently.
    let _resolution = service.resolution.lock().await;
    let mut profile = LyricsProfile::open(auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let mut previous = None;
    let mut check = None;
    if let Some(recording) = recording_id {
        previous = match cache::read(&mut profile.database, recording, policy, Some(query)).await {
            Ok(text) => text,
            Err(_) => {
                eprintln!("Lyrics: local cache read failed");
                None
            }
        };
        if let Some(text) = previous.as_ref().filter(|text| text.format == LyricsFormat::Lrc) {
            return Ok((text.clone(), true));
        }
        check = lookup::read(&mut profile.database, recording, &policy.name, query).await;
        if let Some(entry) = check.as_ref().filter(|entry| entry.next_attempt_at > lookup::now()) {
            return previous.map(|text| (text, true)).ok_or_else(|| entry.error());
        }
        if let Some(text) = previous.as_ref().filter(|_| check.is_none()) {
            lookup::save(&mut profile.database, recording, &policy.name, query, "plain", None).await;
            return Ok((text.clone(), true));
        }
    }
    drop(profile);
    let result = service.resolve(query).await;
    // A logout or profile switch while HTTP was in flight must not disclose
    // the old user's result or write it into another account's cache.
    let mut profile = LyricsProfile::open(auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let resolved = match result {
        Ok(resolved) => resolved,
        Err(error) => {
            if let Some(recording) = recording_id {
                let status = match error {
                    LyricsError::LyricsNotFound if previous.is_some() => Some("plain"),
                    LyricsError::LyricsNotFound => Some("missing"),
                    LyricsError::LyricsUnavailable => Some("retry"),
                    _ => None,
                };
                if let Some(status) = status {
                    lookup::save(&mut profile.database, recording, &policy.name, query, status, check.as_ref()).await;
                }
            }
            return previous.map(|text| (text, true)).ok_or(error);
        }
    };
    let cached = if let Some(recording) = recording_id.filter(|_| policy.can_read_offline()) {
        match cache::write(&mut profile.database, recording, policy, query, &resolved).await {
            Ok(()) => {
                if resolved.text.format == LyricsFormat::Plain {
                    lookup::save(&mut profile.database, recording, &policy.name, query, "plain", None).await;
                }
                true
            }
            Err(_) => {
                eprintln!("Lyrics: local cache write failed");
                false
            }
        }
    } else {
        false
    };
    Ok((resolved.text, cached))
}

#[command]
pub async fn lyrics_offline_cache(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    recording_id: Uuid,
) -> Result<Option<LyricsText>, LyricsError> {
    let mut profile = LyricsProfile::open(&auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    cache::read(
        &mut profile.database,
        recording_id,
        service.adapter.policy(),
        None,
    )
    .await
}
