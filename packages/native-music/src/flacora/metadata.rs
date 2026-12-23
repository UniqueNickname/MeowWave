//! Public Deezer recording metadata for explicitly returned Flacora catalog IDs.
//! Never use this endpoint for audio, authentication, or arbitrary URL fetching.
use reqwest::{redirect::Policy, Client, Url};
use serde_json::{json, Value};
use std::time::Duration;

use super::{clean, isrc};
use crate::provider_registry::{diagnostics, DomainRole, ProviderId};

pub(super) const DEEZER_HOST: &str = "api.deezer.com";
const LIMIT: usize = 256 * 1024;

pub(super) fn deezer_id(url: &Url) -> Option<u64> {
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("deezer.com" | "www.deezer.com"))
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut parts = url.path_segments()?.rev();
    let id = parts.next()?;
    if parts.next()? != "track" || id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse::<u64>().ok().filter(|id| *id > 0)
}

pub(super) fn parse_deezer(id: u64, value: &Value) -> Option<Vec<Value>> {
    if value["id"].as_u64()? != id {
        return None;
    }
    let title = clean(&value["title"], 300)?;
    let artist = clean(&value["artist"]["name"], 128)?;
    let seconds = value["duration"]
        .as_u64()
        .filter(|d| (1..=1200).contains(d))?;
    Some(vec![
        json!({"event":"recording","duration_ms":seconds * 1000,"isrc":isrc(&value["isrc"])}),
        json!({"event":"track","title":title,"artist":artist}),
    ])
}

pub(super) fn fetch(url: &Url, remaining: Duration) -> Option<Vec<Value>> {
    let id = deezer_id(url)?;
    let timeout = remaining.min(Duration::from_secs(4));
    if timeout.is_zero() {
        return None;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(async {
            let client = Client::builder()
                .https_only(true)
                .redirect(Policy::none())
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(2)))
                .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()?;
            let mut response = client
                .get(format!("https://{DEEZER_HOST}/track/{id}"))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            if response.url().host_str() != Some(DEEZER_HOST) {
                return None;
            }
            diagnostics::record(ProviderId::Flacora, DomainRole::Descriptor, DEEZER_HOST);
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                if bytes.len().saturating_add(chunk.len()) > LIMIT {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            parse_deezer(id, &serde_json::from_slice(&bytes).ok()?)
        })
}
