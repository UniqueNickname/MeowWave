//! Profile-bound lyrics commands. Cached text is never sent to the server.
use serde::Serialize;
use tauri::{command, State};
use uuid::Uuid;

use crate::{auth::AuthClient, library::lyrics_profile::LyricsProfile};

use super::{
    cache, lookup, provider::LyricsProvider, service::LyricsService, LyricsError, LyricsQuery,
    LyricsText,
};

mod flight;
mod foreground;

#[derive(Debug, Clone, Serialize)]
pub struct NativeLyricsResponse {
    pub text: Option<LyricsText>,
    pub error: Option<LyricsError>,
    pub cached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'static str>,
}

#[command]
pub async fn lyrics_resolve(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    recording_id: Option<Uuid>,
    query: LyricsQuery,
) -> Result<NativeLyricsResponse, LyricsError> {
    Ok(
        match flight::resolve(&auth, &service, recording_id, &query).await {
            Ok((text, cached, provider)) => NativeLyricsResponse {
                text: Some(text),
                error: None,
                cached,
                provider,
            },
            Err(LyricsError::LyricsNotFound) => NativeLyricsResponse {
                text: None,
                error: None,
                cached: false,
                provider: None,
            },
            Err(error) => NativeLyricsResponse {
                text: None,
                error: Some(error),
                cached: false,
                provider: None,
            },
        },
    )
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
    cache::read_profile(&mut profile, recording_id, service.adapter.policy(), None).await
}
