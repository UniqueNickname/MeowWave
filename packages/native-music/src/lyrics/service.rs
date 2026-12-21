//! Bounded, client-only LRCLIB transport with a process-wide request budget.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use reqwest::Url;
use reqwest::{redirect::Policy, Client, StatusCode};
use tokio::sync::Mutex;

use crate::provider_registry::central::{SourceId, SourceOperation, SourceSnapshot};

use super::{
    lrc_red::network::LrcRedClient,
    lrclib::{lookup_title, LrclibAdapter},
    provider::{LyricsProvider, ResolvedLyrics},
    LyricsError, LyricsQuery,
};

const RESPONSE_LIMIT: usize = 512 * 1024;
const INTERVAL: Duration = Duration::from_millis(500);
const WINDOW: Duration = Duration::from_secs(60);

struct Budget {
    requests: VecDeque<Instant>,
    retry_until: Option<Instant>,
    limit: usize,
}

impl Budget {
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

fn lookup_slots(query: &LyricsQuery, limit: usize) -> usize {
    if query.external_id.is_some() {
        1
    } else if query.album.is_some() {
        limit.min(3)
    } else {
        limit.min(2)
    }
}

fn ordered_sources(snapshot: &SourceSnapshot, lrclib: bool, red: bool) -> Vec<(SourceId, u8)> {
    let mut sources: Vec<_> = [(SourceId::Lrclib, lrclib), (SourceId::LrcRed, red)]
        .into_iter()
        .filter(|(_, installed)| *installed)
        .filter_map(|(source, _)| {
            let rule = snapshot.rule(SourceOperation::Lyrics, source)?;
            rule.enabled.then_some((source, rule.priority))
        })
        .collect();
    sources.sort_by_key(|(_, priority)| *priority);
    sources
}

pub struct LyricsService {
    http: Client,
    pub adapter: LrclibAdapter,
    lrc_red: Option<LrcRedClient>,
    budget: Mutex<Budget>,
    pub resolution: Mutex<()>,
}

impl LyricsService {
    pub fn new() -> Result<Self, reqwest::Error> {
        let enabled = std::env::var("MEOWWAVE_LRCLIB_ENABLED")
            .map(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true"))
            .unwrap_or(true);
        let limit = std::env::var("MEOWWAVE_LRCLIB_REQUESTS_PER_MINUTE")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(30)
            .clamp(1, 30);
        Ok(Self {
            http: Client::builder()
                .redirect(Policy::none())
                .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(10))
                .build()?,
            adapter: LrclibAdapter::new(enabled),
            lrc_red: std::env::var("MEOWWAVE_MUSICBRAINZ_CONTACT")
                .ok()
                .and_then(|contact| LrcRedClient::from_contact(contact.trim())),
            resolution: Mutex::new(()),
            budget: Mutex::new(Budget {
                requests: VecDeque::new(),
                retry_until: None,
                limit,
            }),
        })
    }

    /// A background scheduler can wait without marking another track failed.
    pub async fn request_delay(&self, query: &LyricsQuery) -> Duration {
        let budget = self.budget.lock().await;
        budget.delay(Instant::now(), lookup_slots(query, budget.limit))
    }

    // An admin allow never overrides the installation hard gate. Missing
    // policy fails closed for the provider, not for already authorized text.
    pub fn network_check(&self, snapshot: Option<&SourceSnapshot>) -> Result<(), LyricsError> {
        let policy = self.adapter.policy();
        if !policy.enabled {
            return Err(LyricsError::LyricsProviderDisabled);
        }
        if !policy.license.allow_display {
            return Err(LyricsError::LyricsLicenseDenied);
        }
        let rule = snapshot
            .and_then(|s| s.rule(SourceOperation::Lyrics, SourceId::Lrclib))
            .ok_or(LyricsError::LyricsUnavailable)?;
        if !rule.enabled {
            return Err(LyricsError::LyricsProviderDisabled);
        }
        Ok(())
    }

    pub fn lrc_red_available(&self) -> bool {
        self.lrc_red.is_some()
    }

    /// Only eligible transports participate; priority controls invocation
    /// order and equal-quality ties, not the evidence itself.
    pub fn foreground_order(
        &self,
        snapshot: &SourceSnapshot,
        need_lrclib: bool,
    ) -> Vec<(SourceId, u8)> {
        ordered_sources(
            snapshot,
            need_lrclib && self.network_check(Some(snapshot)).is_ok(),
            self.lrc_red_available(),
        )
    }

    // Foreground-only until the provider's offline/Storage rules are known.
    pub async fn resolve_lrc_red(
        &self,
        query: &LyricsQuery,
        snapshot: &SourceSnapshot,
    ) -> Result<ResolvedLyrics, ResolveFailure> {
        if !snapshot.allows(SourceOperation::Lyrics, SourceId::LrcRed) {
            return Err(ResolveFailure::request(LyricsError::LyricsProviderDisabled));
        }
        let client = self.lrc_red.as_ref().ok_or_else(|| {
            ResolveFailure::new(LyricsError::LyricsProviderDisabled, "missing_contact")
        })?;
        client
            .resolve(query)
            .await
            .map(|candidate| candidate.response)
            .map_err(|failure| ResolveFailure::new(failure.lyrics_error(), failure.reason()))
    }

    pub async fn resolve(
        &self,
        query: &LyricsQuery,
        snapshot: Option<&SourceSnapshot>,
    ) -> Result<ResolvedLyrics, LyricsError> {
        self.resolve_detailed(query, snapshot)
            .await
            .map_err(|failure| failure.error)
    }

    pub async fn resolve_detailed(
        &self,
        query: &LyricsQuery,
        snapshot: Option<&SourceSnapshot>,
    ) -> Result<ResolvedLyrics, ResolveFailure> {
        self.network_check(snapshot).map_err(|error| {
            if error == LyricsError::LyricsUnavailable {
                ResolveFailure::unavailable("policy")
            } else {
                ResolveFailure::request(error)
            }
        })?;
        let mut url = self
            .adapter
            .request_url(query)
            .map_err(ResolveFailure::request)?;
        let limit = self.budget.lock().await.limit;
        let has_album = query.album.is_some() && query.external_id.is_none();
        let slots = lookup_slots(query, limit);
        let fallback = slots >= 2;
        // A one-request budget cannot support a two-request lookup. Search
        // broadly and still rank and validate candidates against the full query.
        if has_album && !fallback {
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
        match first {
            // Search returns a list; an incompatible response must not block
            // an independent single-record metadata lookup.
            Err(failure) if fallback && matches!(failure.reason, "response" | "response_size") => {
                match self.resolve_exact(query).await {
                    Err(exact)
                        if slots == 3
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
        }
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
        let mut response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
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
            .content_length()
            .is_some_and(|length| length > RESPONSE_LIMIT as u64)
        {
            return Err(ResolveFailure::unavailable("response_size"));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| ResolveFailure::unavailable("network"))?
        {
            if chunk.len() > RESPONSE_LIMIT - bytes.len() {
                return Err(ResolveFailure::unavailable("response_size"));
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests;
