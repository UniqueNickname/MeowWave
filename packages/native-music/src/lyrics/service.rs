//! Bounded, client-only LRCLIB transport with a process-wide request budget.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use reqwest::Url;
use reqwest::{redirect::Policy, Client, StatusCode};
use tokio::sync::Mutex;

use super::{
    lrclib::{lookup_title, LrclibAdapter},
    provider::{LyricsProvider, ResolvedLyrics},
    LyricsError, LyricsQuery,
};

// v1 records now also contain raw Lyricsfile YAML (including word timings).
// Bound metadata-only lists separately from full records and legacy lists.
const SUMMARY_LIMIT: usize = 512 * 1024;
const RECORD_LIMIT: usize = 4 * 1024 * 1024;
const LEGACY_SEARCH_LIMIT: usize = 8 * 1024 * 1024;

fn response_limit(path: &str) -> usize {
    match path {
        "/api/v2/search" => SUMMARY_LIMIT,
        "/api/search" => LEGACY_SEARCH_LIMIT,
        _ => RECORD_LIMIT,
    }
}
const INTERVAL: Duration = Duration::from_millis(500);
const WINDOW: Duration = Duration::from_secs(60);
const SUMMARY_RECHECK: Duration = Duration::from_secs(3_600);

struct Budget {
    requests: VecDeque<Instant>,
    retry_until: Option<Instant>,
    summary_disabled_until: Option<Instant>,
    limit: usize,
}

impl Budget {
    fn can_probe_summary(&self, query: &LyricsQuery, now: Instant) -> bool {
        let required = if query.album.is_some() { 4 } else { 3 };
        query.external_id.is_none()
            && self.limit >= required
            && self.summary_disabled_until.is_none_or(|until| now >= until)
    }

    fn lookup_slots(&self, query: &LyricsQuery, now: Instant) -> usize {
        lookup_slots(query, self.limit, self.can_probe_summary(query, now))
    }

    fn delay(&self, now: Instant, slots: usize) -> Duration {
        let retry = self
            .retry_until
            .map_or(Duration::ZERO, |until| until.saturating_duration_since(now));
        let interval = self.requests.back().map_or(Duration::ZERO, |last| {
            INTERVAL.saturating_sub(now.saturating_duration_since(*last))
        });
        let active: Vec<_> = self
            .requests
            .iter()
            .filter(|time| now.saturating_duration_since(**time) < WINDOW)
            .collect();
        let excess = (active.len() + slots.min(self.limit)).saturating_sub(self.limit);
        let window = excess
            .checked_sub(1)
            .and_then(|index| active.get(index))
            .map_or(Duration::ZERO, |time| {
                WINDOW.saturating_sub(now.saturating_duration_since(**time))
            });
        retry.max(interval).max(window)
    }

    fn reserve(&mut self, now: Instant) -> bool {
        while self
            .requests
            .front()
            .is_some_and(|time| now.duration_since(*time) >= WINDOW)
        {
            self.requests.pop_front();
        }
        if self.retry_until.is_some_and(|until| now < until)
            || self.requests.len() >= self.limit
            || self
                .requests
                .back()
                .is_some_and(|last| now.duration_since(*last) < INTERVAL)
        {
            return false;
        }
        self.requests.push_back(now);
        true
    }
}

/// A bounded diagnostic code; never contains track metadata or a URL.
#[derive(Debug)]
pub struct ResolveFailure {
    pub error: LyricsError,
    pub reason: &'static str,
}

impl ResolveFailure {
    fn new(error: LyricsError, reason: &'static str) -> Self {
        Self { error, reason }
    }

    fn unavailable(reason: &'static str) -> Self {
        Self::new(LyricsError::LyricsUnavailable, reason)
    }

    fn request(error: LyricsError) -> Self {
        let reason = match error {
            LyricsError::LyricsProviderDisabled => "disabled",
            LyricsError::LyricsLicenseDenied => "license",
            _ => "metadata",
        };
        Self::new(error, reason)
    }

    fn decode(error: LyricsError) -> Self {
        let reason = if error == LyricsError::LyricsNotFound {
            "missing"
        } else {
            "response"
        };
        Self::new(error, reason)
    }
}

fn lookup_slots(query: &LyricsQuery, limit: usize, probe: bool) -> usize {
    if query.external_id.is_some() {
        1
    } else {
        let stable = if query.album.is_some() { 3 } else { 2 };
        limit.min(stable + usize::from(probe))
    }
}

fn is_provider_pause(failure: &ResolveFailure) -> bool {
    matches!(
        failure.reason,
        "http_429" | "http_503" | "rate_limited" | "network"
    )
}

pub struct LyricsService {
    http: Client,
    pub adapter: LrclibAdapter,
    budget: Mutex<Budget>,
    pub resolution: Mutex<()>,
    #[cfg(test)]
    test_origin: Option<Url>,
}

impl LyricsService {
    pub fn new() -> Result<Self, reqwest::Error> {
        let enabled = !cfg!(feature = "offline-fixtures");
        let limit = 30;
        Ok(Self {
            http: Client::builder()
                .redirect(Policy::none())
                .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .build()?,
            adapter: LrclibAdapter::new(enabled),
            resolution: Mutex::new(()),
            #[cfg(test)]
            test_origin: None,
            budget: Mutex::new(Budget {
                requests: VecDeque::new(),
                retry_until: None,
                summary_disabled_until: None,
                limit,
            }),
        })
    }

    /// A background scheduler can wait without marking another track failed.
    pub async fn request_delay(&self, query: &LyricsQuery) -> Duration {
        let budget = self.budget.lock().await;
        let now = Instant::now();
        budget.delay(now, budget.lookup_slots(query, now))
    }

    pub async fn resolve(&self, query: &LyricsQuery) -> Result<ResolvedLyrics, LyricsError> {
        self.resolve_detailed(query)
            .await
            .map_err(|failure| failure.error)
    }

    pub async fn resolve_detailed(
        &self,
        query: &LyricsQuery,
    ) -> Result<ResolvedLyrics, ResolveFailure> {
        let mut url = self
            .adapter
            .request_url(query)
            .map_err(ResolveFailure::request)?;
        let (limit, probe, mut slots) = {
            let budget = self.budget.lock().await;
            let now = Instant::now();
            (
                budget.limit,
                budget.can_probe_summary(query, now),
                budget.lookup_slots(query, now),
            )
        };
        let has_album = query.album.is_some() && query.external_id.is_none();
        let mut summary_failure = None;
        if probe {
            let mut summary_url = url.clone();
            summary_url.set_path("/api/v2/search");
            slots -= 1;
            let candidate = match self.fetch(summary_url).await {
                Ok(bytes) => self
                    .adapter
                    .summary_candidate(query, &bytes)
                    .map_err(ResolveFailure::decode),
                Err(failure) => Err(failure),
            };
            match candidate {
                Ok(Some(id)) => {
                    slots -= 1;
                    let mut selected = query.clone();
                    selected.external_id = Some(id.to_string());
                    match self.resolve_exact_id(&selected).await {
                        Ok(result) => return Ok(result),
                        Err(failure) if is_provider_pause(&failure) => return Err(failure),
                        Err(failure) => {
                            summary_failure =
                                Some(if failure.error == LyricsError::LyricsNotFound {
                                    ResolveFailure::unavailable("response")
                                } else {
                                    failure
                                });
                        }
                    }
                }
                Ok(None) => {}
                Err(failure) if is_provider_pause(&failure) => return Err(failure),
                // v2 is beta. A non-rate-limit failure must not make a
                // successful stable v1 lookup (including an empty list) fail.
                Err(_) => {}
            }
        }
        let fallback = slots >= 2;
        // A one-request budget cannot support a two-request lookup. Search
        // broadly and still rank and validate candidates against the full query.
        if has_album && !fallback && limit == 1 {
            url.query_pairs_mut()
                .clear()
                .append_pair("track_name", &lookup_title(&query.title, &query.artist))
                .append_pair("artist_name", &query.artist);
        }
        let first = match self.fetch(url).await {
            Ok(bytes) => self
                .adapter
                .decode(query, &bytes)
                .map_err(ResolveFailure::decode),
            Err(failure) => Err(failure),
        };
        let result = match first {
            // Search returns a list; an incompatible response must not block
            // an independent single-record metadata lookup.
            Err(failure) if fallback && matches!(failure.reason, "response" | "response_size") => {
                match self.resolve_exact(query).await {
                    Err(exact)
                        if slots >= 3
                            && has_album
                            && (exact.error == LyricsError::LyricsNotFound
                                || matches!(exact.reason, "response" | "response_size")) =>
                    {
                        match self.resolve_without_album(query).await {
                            Err(broad) if broad.error == LyricsError::LyricsNotFound => {
                                Err(failure)
                            }
                            result => result,
                        }
                    }
                    Err(exact) if exact.error == LyricsError::LyricsNotFound => Err(failure),
                    result => result,
                }
            }
            Err(failure)
                if fallback && has_album && failure.error == LyricsError::LyricsNotFound =>
            {
                self.resolve_without_album(query).await
            }
            result => result,
        };
        // A failed selected-ID lookup is not evidence that lyrics
        // are absent when the fallback index cannot find a record.
        match (result, summary_failure) {
            (Err(failure), Some(previous))
                if failure.error == LyricsError::LyricsNotFound
                    && previous.error != LyricsError::LyricsNotFound =>
            {
                Err(previous)
            }
            (result, _) => result,
        }
    }

    async fn resolve_exact_id(
        &self,
        query: &LyricsQuery,
    ) -> Result<ResolvedLyrics, ResolveFailure> {
        let url = self
            .adapter
            .request_url(query)
            .map_err(ResolveFailure::request)?;
        let bytes = self.fetch(url).await?;
        self.adapter
            .decode_exact(query, &bytes)
            .map_err(ResolveFailure::decode)
    }

    async fn resolve_without_album(
        &self,
        query: &LyricsQuery,
    ) -> Result<ResolvedLyrics, ResolveFailure> {
        let mut url = self
            .adapter
            .request_url(query)
            .map_err(ResolveFailure::request)?;
        url.query_pairs_mut()
            .clear()
            .append_pair("track_name", &lookup_title(&query.title, &query.artist))
            .append_pair("artist_name", &query.artist);
        let bytes = self.fetch(url).await?;
        self.adapter
            .decode(query, &bytes)
            .map_err(ResolveFailure::decode)
    }

    async fn resolve_exact(&self, query: &LyricsQuery) -> Result<ResolvedLyrics, ResolveFailure> {
        let url = self
            .adapter
            .exact_url(query)
            .map_err(ResolveFailure::request)?;
        let bytes = self.fetch(url).await?;
        self.adapter
            .decode_exact(query, &bytes)
            .map_err(ResolveFailure::decode)
    }

    async fn fetch(&self, url: Url) -> Result<Vec<u8>, ResolveFailure> {
        let mut budget = self.budget.lock().await;
        if let Some(last) = budget.requests.back() {
            let wait = INTERVAL.saturating_sub(last.elapsed());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        if !budget.reserve(Instant::now()) {
            return Err(ResolveFailure::unavailable("rate_limited"));
        }
        let exact = url.path().starts_with("/api/get");
        let limit = response_limit(url.path());
        let stage = if exact {
            "record"
        } else if url.path() == "/api/v2/search" {
            "summary"
        } else {
            "legacy search"
        };
        #[cfg(test)]
        let url = if let Some(origin) = &self.test_origin {
            let mut local = origin.clone();
            local.set_path(url.path());
            local.set_query(url.query());
            local
        } else {
            url
        };
        let mut response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::ACCEPT_ENCODING, "identity")
            .send()
            .await
            .map_err(|_| ResolveFailure::unavailable("network"))?;
        if matches!(
            response.status(),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
        ) {
            let seconds = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(60)
                .clamp(1, 86_400);
            budget.retry_until = Instant::now().checked_add(Duration::from_secs(seconds));
        }
        if stage == "summary"
            && matches!(
                response.status(),
                StatusCode::NOT_FOUND
                    | StatusCode::METHOD_NOT_ALLOWED
                    | StatusCode::NOT_IMPLEMENTED
            )
        {
            // v2 is optional; do not spend a slot on a known unsupported
            // endpoint for every track. A later request rechecks availability.
            budget.summary_disabled_until = Instant::now().checked_add(SUMMARY_RECHECK);
        }
        if exact && response.status() == StatusCode::NOT_FOUND {
            return Err(ResolveFailure::new(LyricsError::LyricsNotFound, "missing"));
        }
        if !response.status().is_success() {
            let reason = match response.status() {
                StatusCode::TOO_MANY_REQUESTS => "http_429",
                StatusCode::SERVICE_UNAVAILABLE => "http_503",
                _ => "http",
            };
            return Err(ResolveFailure::unavailable(reason));
        }
        if response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/html"))
        {
            eprintln!("Lyrics: LRCLIB {stage} returned HTML instead of JSON");
            return Err(ResolveFailure::unavailable("response"));
        }
        if let Some(length) = response
            .content_length()
            .filter(|length| *length > limit as u64)
        {
            eprintln!("Lyrics: LRCLIB {stage} response size {length} exceeds {limit}");
            return Err(ResolveFailure::unavailable("response_size"));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ResolveFailure::unavailable("network"))?
        {
            if chunk.len() > limit - bytes.len() {
                eprintln!("Lyrics: LRCLIB {stage} streamed response exceeds {limit}");
                return Err(ResolveFailure::unavailable("response_size"));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
