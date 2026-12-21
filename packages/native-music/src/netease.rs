//! Anonymous NetEase catalogue requests; audio transport is the existing yt-dlp runtime.
use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

use reqwest::{redirect, Client, StatusCode};
use serde::Deserialize;

use crate::{ExternalTrack, MusicError, MusicProvider, PreparedAudio};

const SEARCH: &str = "https://music.163.com/api/search/get";
const DETAIL: &str = "https://music.163.com/api/song/detail/";
const RESPONSE_LIMIT: usize = 512 * 1024;
const MAX_DURATION_MS: u64 = 1_200_000;
static COOLDOWN: Mutex<Option<Instant>> = Mutex::new(None);
#[cfg(test)]
pub(crate) static TEST_FLOW: Mutex<()> = Mutex::new(());

#[derive(Deserialize)]
struct Envelope {
    code: u16,
    #[serde(default)]
    songs: Vec<Song>,
    result: Option<SearchResult>,
}

#[derive(Deserialize)]
struct SearchResult {
    #[serde(default)]
    songs: Vec<Song>,
}

#[derive(Deserialize)]
struct Credit {
    name: String,
}

#[derive(Deserialize)]
struct Song {
    id: u64,
    name: String,
    duration: u64,
    fee: Option<u8>,
    status: Option<i16>,
    audition: Option<serde_json::Value>,
    #[serde(default)]
    artists: Vec<Credit>,
    privilege: Option<Privilege>,
}

#[derive(Deserialize)]
struct Privilege {
    st: Option<i16>,
    pl: Option<u32>,
    dl: Option<u32>,
}

impl Song {
    fn duration(&self, download: bool) -> Option<u64> {
        let privilege = self.privilege.as_ref();
        if self.id == 0
            || self.name.trim().is_empty()
            || !(1..=MAX_DURATION_MS).contains(&self.duration)
            || self.status.is_some_and(|status| status < 0)
            || self.audition.is_some()
            || privilege
                .and_then(|p| p.st)
                .is_some_and(|status| status < 0)
            || privilege.and_then(|p| p.pl) == Some(0)
        {
            return None;
        }
        // NetEase distinguishes unrestricted tracks (0) and free listening (8).
        // Listening alone is not permission to save a permanent copy.
        let allowed = match (self.fee, download, privilege.and_then(|p| p.dl)) {
            (Some(0), true, Some(0)) => false,
            (Some(0), _, _) | (Some(8), false, _) => true,
            (Some(8), true, Some(rate)) => rate > 0,
            _ => false,
        };
        allowed.then_some(self.duration)
    }

    fn track(self) -> Option<ExternalTrack> {
        let duration_ms = self.duration(false)?;
        let artists: Vec<_> = self
            .artists
            .into_iter()
            .map(|credit| credit.name)
            .filter(|name| !name.trim().is_empty())
            .collect();
        if artists.is_empty() {
            return None;
        }
        Some(ExternalTrack {
            provider: MusicProvider::Netease,
            external_id: self.id.to_string(),
            title: self.name,
            channel: Some(artists.join(", ")),
            artists,
            duration_ms: Some(duration_ms),
        })
    }
}

fn mark_cooldown(delay: Option<Duration>) {
    if let Ok(mut slot) = COOLDOWN.lock() {
        let until = crate::retry_after::deadline(Instant::now(), delay);
        *slot = Some(slot.map_or(until, |previous| previous.max(until)));
    }
}

fn in_cooldown() -> bool {
    COOLDOWN
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .is_some_and(|deadline| deadline > Instant::now())
}

fn network_error(error: reqwest::Error) -> MusicError {
    if error.is_timeout() {
        MusicError::ProviderTimeout
    } else {
        MusicError::ProviderFailed
    }
}

fn status_error(code: u16, retry_after: Option<Duration>) -> MusicError {
    match code {
        401 | 403 | 404 => MusicError::ProviderUnavailable,
        429 => {
            mark_cooldown(retry_after);
            MusicError::DiscoveryBusy
        }
        408 | 504 => MusicError::ProviderTimeout,
        _ => MusicError::ProviderFailed,
    }
}

fn json(
    endpoint: &'static str,
    params: &[(&str, &str)],
    current: &impl Fn() -> bool,
) -> Result<Envelope, MusicError> {
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    if in_cooldown() {
        return Err(MusicError::DiscoveryBusy);
    }
    // Fixed HTTPS destinations and no redirects. Requests never carry
    // account cookies, client impersonation headers, or location overrides.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderFailed)?;
    runtime.block_on(async {
        let fetch = async {
            let client = Client::builder()
                .redirect(redirect::Policy::none())
                .timeout(Duration::from_secs(12))
                .build()
                .map_err(network_error)?;
            let mut url = reqwest::Url::parse(endpoint).map_err(|_| MusicError::ProviderFailed)?;
            url.query_pairs_mut().extend_pairs(params.iter().copied());
            let mut response = crate::transport::send(client.get(url)).await.map_err(network_error)?;
            crate::provider_registry::diagnostics::record(
                crate::provider_registry::ProviderId::Netease,
                if endpoint == SEARCH { crate::provider_registry::DomainRole::Search } else { crate::provider_registry::DomainRole::Descriptor },
                "music.163.com",
            );
            let status = response.status();
            crate::search_trace::event("netease_http_response", || {
                serde_json::json!({"operation": if endpoint == SEARCH { "search" } else { "detail" }, "status": status.as_u16()})
            });
            if status != StatusCode::OK {
                return Err(status_error(status.as_u16(), crate::retry_after::delay(response.headers(), SystemTime::now())));
            }
            if response.content_length().is_some_and(|len| len > RESPONSE_LIMIT as u64) {
                return Err(MusicError::ProviderFailed);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(network_error)? {
                if chunk.len() > RESPONSE_LIMIT - bytes.len() {
                    return Err(MusicError::ProviderFailed);
                }
                bytes.extend_from_slice(&chunk);
            }
            let value: Envelope = serde_json::from_slice(&bytes).map_err(|_| MusicError::ProviderFailed)?;
            if value.code == 200 { Ok(value) } else { Err(status_error(value.code, None)) }
        };
        tokio::select! {
            biased;
            _ = async {
                while current() { tokio::time::sleep(Duration::from_millis(75)).await; }
            } => Err(MusicError::ProviderFailed),
            value = fetch => value,
        }
    })
}

pub(super) fn search(
    query: &str,
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 200 || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    if MusicProvider::Netease.valid_id(query) {
        let song = detail(query, &current)?;
        return Ok(song.track().into_iter().collect());
    }
    let response = json(
        SEARCH,
        &[("s", query), ("type", "1"), ("limit", "10")],
        &current,
    )?;
    Ok(response
        .result
        .ok_or(MusicError::ProviderFailed)?
        .songs
        .into_iter()
        .take(10)
        .filter_map(Song::track)
        .collect())
}

fn detail(id: &str, current: &impl Fn() -> bool) -> Result<Song, MusicError> {
    if !MusicProvider::Netease.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    let ids = format!("[{id}]");
    let response = json(DETAIL, &[("id", id), ("ids", &ids)], current)?;
    exact_song(response.songs, id)
}

fn exact_song(mut songs: Vec<Song>, id: &str) -> Result<Song, MusicError> {
    if songs.len() != 1 || songs[0].id.to_string() != id {
        return Err(MusicError::ProviderUnavailable);
    }
    Ok(songs.remove(0))
}

fn availability(id: &str, download: bool, current: &impl Fn() -> bool) -> Result<u64, MusicError> {
    detail(id, current)?
        .duration(download)
        .ok_or(MusicError::ProviderUnavailable)
}

pub(super) fn probe(
    id: &str,
    download: bool,
    current: &impl Fn() -> bool,
) -> Result<(), MusicError> {
    let expected = availability(id, download, current)?;
    let grant = crate::ytdlp::netease::resolve(id, expected, current)?;
    media::probe(grant, current)
}

pub(super) fn prepare(
    id: &str,
    root: Option<&Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let current = || progress(0);
    let expected = availability(id, root.is_some(), &current)?;
    let grant = crate::ytdlp::netease::resolve(id, expected, &current)?;
    media::prepare(grant, expected, root, progress)
}

mod media;

#[cfg(test)]
mod tests;
