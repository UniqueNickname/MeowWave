//! Profile-bound lyrics commands. Cached text is never sent to the server.
use serde::{Deserialize, Serialize};
use tauri::{command, State};
use uuid::Uuid;

use crate::auth::{lyrics_profile::LyricsProfile, AuthClient};

use super::{
    cache, provider::LyricsProvider, service::LyricsService, LyricsError, LyricsQuery, LyricsText,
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
    let mut profile = LyricsProfile::open(auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    if let Some(recording) = recording_id {
        match cache::read(&mut profile.database, recording, policy, Some(query)).await {
            Ok(Some(text)) => return Ok((text, true)),
            Ok(None) => {}
            Err(_) => eprintln!("Lyrics: local cache read failed"),
        }
    }
    let scope = profile.scope.clone();
    drop(profile);
    let resolved = service.resolve(query).await?;
    // A logout or profile switch while HTTP was in flight must not disclose
    // the old user's result or write it into another account's cache.
    let mut profile = LyricsProfile::open(auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let cached = if let Some(recording) = recording_id.filter(|_| policy.can_read_offline()) {
        match cache::write(&mut profile.database, recording, policy, query, &resolved).await {
            Ok(()) => true,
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
