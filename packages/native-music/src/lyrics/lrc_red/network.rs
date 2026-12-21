//! Anonymous foreground-only access. Never persist provider payloads.
use std::time::{Duration, Instant};

use reqwest::{header, redirect::Policy, Client, StatusCode, Url};
use tokio::sync::Mutex;

use super::{decode_candidate, isrc, matches_recording, LrcRedCandidate, LrcRedRecording};
use crate::lyrics::{LyricsError, LyricsQuery};

const BASE: &str = "https://lrc.red/";
const MAX_BODY: usize = 512 * 1024;
const MIN_INTERVAL: Duration = Duration::from_secs(2);

pub struct LrcRedClient {
    http: Client,
    budget: Mutex<Option<Instant>>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum NetworkFailure {
    NoMatch,
    Busy,
    Forbidden,
    RateLimited,
    Timeout,
    Network,
    Response,
}

impl NetworkFailure {
    pub fn reason(self) -> &'static str {
        match self {
            Self::NoMatch => "missing",
            Self::Busy => "rate_limited",
            Self::Forbidden => "http_403",
            Self::RateLimited => "http_429",
            Self::Timeout => "timeout",
            Self::Network => "network",
            Self::Response => "response",
        }
    }

    pub fn lyrics_error(self) -> LyricsError {
        match self {
            Self::NoMatch => LyricsError::LyricsNotFound,
            _ => LyricsError::LyricsUnavailable,
        }
    }
}

fn contact_header(contact: &str) -> Option<header::HeaderValue> {
    let (local, domain) = contact.split_once('@')?;
    if local.is_empty()
        || !domain.contains('.')
        || contact.len() > 254
        || !local
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
        || !domain
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        || domain.split('.').any(|part| part.is_empty())
    {
        return None;
    }
    header::HeaderValue::from_str(&format!(
        "MeowWave/{} (https://github.com/UniqueNickname/MeowWave; {contact})",
        env!("CARGO_PKG_VERSION")
    ))
    .ok()
}

fn url(path: &str) -> Result<Url, NetworkFailure> {
    Url::parse(BASE)
        .and_then(|base| base.join(path))
        .map_err(|_| NetworkFailure::Response)
}

impl LrcRedClient {
    pub fn from_contact(contact: &str) -> Option<Self> {
        let http = Client::builder()
            .user_agent(contact_header(contact)?)
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;
        Some(Self {
            http,
            budget: Mutex::new(None),
        })
    }

    pub async fn resolve(&self, query: &LyricsQuery) -> Result<LrcRedCandidate, NetworkFailure> {
        if query.title.trim().is_empty()
            || query.artist.trim().is_empty()
            || query.title.len() > 512
            || query.artist.len() > 512
            || query
                .title
                .chars()
                .chain(query.artist.chars())
                .any(char::is_control)
            || query
                .duration_ms
                .is_none_or(|duration| duration == 0 || duration > 86_400_000)
        {
            return Err(NetworkFailure::NoMatch);
        }
        // Numeric external IDs belong to LRCLIB. They do not identify a
        // recording on this provider and must not disable its metadata path.
        let mut metadata_query;
        let query = if query.external_id.as_ref().is_some_and(|id| {
            !id.is_empty() && id.len() <= 20 && id.bytes().all(|digit| digit.is_ascii_digit())
        }) {
            metadata_query = query.clone();
            metadata_query.external_id = None;
            &metadata_query
        } else {
            query
        };
        let mut budget = self.budget.try_lock().map_err(|_| NetworkFailure::Busy)?;
        if budget.is_some_and(|until| until > Instant::now()) {
            return Err(NetworkFailure::Busy);
        }
        *budget = Instant::now().checked_add(MIN_INTERVAL);
        let mut search = url("search.json")?;
        search
            .query_pairs_mut()
            .append_pair("q", &format!("{} {}", query.title, query.artist));
        let bytes = self.fetch(search, "application/json", &mut budget).await?;
        let (lookup, recording) = select(&bytes, query)?;
        let path = format!("s/{lookup}.ttml");
        let bytes = self
            .fetch(
                url(&path)?,
                "application/ttml+xml, application/xml, text/xml",
                &mut budget,
            )
            .await?;
        let ttml = std::str::from_utf8(&bytes).map_err(|_| NetworkFailure::Response)?;
        decode_candidate(query, &recording, ttml).map_err(|error| match error {
            LyricsError::LyricsNotFound => NetworkFailure::NoMatch,
            _ => NetworkFailure::Response,
        })
    }

    async fn fetch(
        &self,
        target: Url,
        accept: &'static str,
        blocked_until: &mut Option<Instant>,
    ) -> Result<Vec<u8>, NetworkFailure> {
        let map = |error: reqwest::Error| {
            if error.is_timeout() {
                NetworkFailure::Timeout
            } else {
                NetworkFailure::Network
            }
        };
        let mut response = self
            .http
            .get(target)
            .header(header::ACCEPT, accept)
            .send()
            .await
            .map_err(map)?;
        match response.status() {
            StatusCode::NOT_FOUND => return Err(NetworkFailure::NoMatch),
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => {
                *blocked_until = Instant::now().checked_add(Duration::from_secs(3600));
                return Err(NetworkFailure::Forbidden);
            }
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                let seconds = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(60)
                    .clamp(1, 86_400);
                *blocked_until = Instant::now().checked_add(Duration::from_secs(seconds));
                return Err(NetworkFailure::RateLimited);
            }
            status if !status.is_success() => return Err(NetworkFailure::Network),
            _ => {}
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_BODY as u64)
        {
            return Err(NetworkFailure::Response);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(map)? {
            if chunk.len() > MAX_BODY - body.len() {
                return Err(NetworkFailure::Response);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

#[derive(serde::Deserialize)]
struct Search {
    hits: Vec<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct Hit {
    isrc: String,
    title: String,
    artist: String,
    duration: f64,
}

fn select(data: &[u8], query: &LyricsQuery) -> Result<(String, LrcRedRecording), NetworkFailure> {
    let response: Search = serde_json::from_slice(data).map_err(|_| NetworkFailure::Response)?;
    if response.hits.len() > 100 {
        return Err(NetworkFailure::Response);
    }
    let mut found: Option<(String, LrcRedRecording)> = None;
    for hit in response.hits {
        let Ok(hit) = serde_json::from_value::<Hit>(hit) else {
            continue;
        };
        if !isrc(&hit.isrc) || !(0.0..=86_400.0).contains(&hit.duration) {
            continue;
        }
        let key = hit.isrc.to_ascii_uppercase();
        let candidate = LrcRedRecording {
            isrc: key.clone(),
            title: hit.title,
            artist: hit.artist,
            duration_ms: (hit.duration * 1000.0).round() as u64,
            // No version is inferred from an untrusted catalog search response.
            version_kind: None,
        };
        if !matches_recording(query, &candidate) {
            continue;
        }
        if found.as_ref().is_some_and(|(old, _)| old != &key) {
            return Err(NetworkFailure::NoMatch);
        }
        found = Some((key, candidate));
    }
    found.ok_or(NetworkFailure::NoMatch)
}

#[cfg(test)]
mod tests;
