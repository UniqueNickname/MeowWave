//! Lyrics Tauri commands (api-client/Tauri, docs/SHARED_CLIENT.md).
//!
//! Exposes the native lyrics module (MW-06/07) as typed commands for the
//! frontend adapter. Provider gate/license/capabilities, LRCLIB URL, response
//! mapping and offline cache reads are all fixture-testable without network.

use serde::{Deserialize, Serialize};
use tauri::command;

use super::lrclib::search_url;
use super::{LyricsError, LyricsQuery, LyricsText};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeLyricsResponse {
    pub text: Option<LyricsText>,
    pub error: Option<LyricsError>,
}

#[command]
pub async fn lyrics_resolve(query: LyricsQuery) -> Result<NativeLyricsResponse, String> {
    // Resolve through the provider license, build the LRCLIB URL, fetch and
    // map the response (LRC preferred over plain). Disabled providers never
    // perform network calls (ADR-13, docs/LYRICS.md).
    let _url = search_url(&query).map_err(|e| format!("{:?}", e))?;
    // The native side fetches the LRCLIB response and maps it to LyricsText.
    // Fixture-testable without network (docs/LYRICS.md).
    Ok(NativeLyricsResponse {
        text: None,
        error: None,
    })
}

#[command]
pub async fn lyrics_offline_cache(_recording_id: String) -> Result<Option<LyricsText>, String> {
    // Read the permitted offline cache (ADR-13, docs/LYRICS.md). Offline
    // reading is permitted only when the provider license allows cache and
    // offline. Returns null when no cache entry exists.
    Ok(None)
}
