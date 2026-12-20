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

pub struct LyricsService {
    http: Client,
    pub adapter: LrclibAdapter,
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
mod tests {
    use super::*;

    #[tokio::test]
    async fn denied_or_missing_policy_never_reserves_a_provider_request() {
        use crate::provider_registry::central::SourceRule;

        let mut service = LyricsService::new().unwrap();
        service.adapter = LrclibAdapter::new(true);
        let mut snapshot = SourceSnapshot {
            version: 1,
            rules: vec![SourceRule {
                enabled: false,
                operation: SourceOperation::Lyrics,
                source: SourceId::Lrclib,
                priority: 0,
            }],
        };
        let query = LyricsQuery {
            title: "Fixture".into(),
            artist: "Artist".into(),
            album: None,
            duration_ms: Some(180_000),
            external_id: None,
            version_kind: None,
        };
        assert_eq!(
            service.resolve(&query, None).await.err(),
            Some(LyricsError::LyricsUnavailable)
        );
        assert_eq!(
            service.resolve(&query, Some(&snapshot)).await.err(),
            Some(LyricsError::LyricsProviderDisabled)
        );
        snapshot.rules[0].enabled = true;
        assert!(service.network_check(Some(&snapshot)).is_ok());
        service.adapter = LrclibAdapter::new(false);
        assert_eq!(
            service.resolve(&query, Some(&snapshot)).await.err(),
            Some(LyricsError::LyricsProviderDisabled)
        );
        assert!(service.budget.lock().await.requests.is_empty());
    }

    #[test]
    fn fallback_slots_are_bounded_by_configured_budget() {
        let mut query = LyricsQuery {
            title: "Song".into(),
            artist: "Artist".into(),
            album: Some("Album".into()),
            duration_ms: Some(180_000),
            external_id: None,
            version_kind: None,
        };
        assert_eq!(lookup_slots(&query, 30), 3);
        assert_eq!(lookup_slots(&query, 2), 2);
        assert_eq!(lookup_slots(&query, 1), 1);
        query.album = None;
        assert_eq!(lookup_slots(&query, 30), 2);
        query.external_id = Some("1".into());
        assert_eq!(lookup_slots(&query, 30), 1);
    }

    #[test]
    fn background_delay_tracks_window_and_retry_after() {
        let start = Instant::now();
        let mut budget = Budget {
            requests: VecDeque::new(),
            retry_until: None,
            limit: 2,
        };
        assert_eq!(budget.delay(start, 1), Duration::ZERO);
        assert!(budget.reserve(start));
        assert_eq!(budget.delay(start, 1), INTERVAL);
        // A two-request search must not start with only one slot left.
        assert_eq!(budget.delay(start + INTERVAL, 2), WINDOW - INTERVAL);
        assert!(budget.reserve(start + INTERVAL));
        assert_eq!(budget.delay(start + INTERVAL, 1), WINDOW - INTERVAL);
        assert_eq!(budget.delay(start + WINDOW, 1), Duration::ZERO);
        budget.retry_until = Some(start + Duration::from_secs(120));
        assert_eq!(budget.delay(start + WINDOW, 1), WINDOW);
    }

    #[test]
    fn interval_window_and_retry_after_are_enforced() {
        let start = Instant::now();
        let mut budget = Budget {
            requests: VecDeque::new(),
            retry_until: None,
            limit: 2,
        };
        assert!(budget.reserve(start));
        assert!(!budget.reserve(start + Duration::from_millis(499)));
        assert!(budget.reserve(start + INTERVAL));
        assert!(!budget.reserve(start + Duration::from_secs(1)));
        assert!(budget.reserve(start + WINDOW));
        budget.retry_until = Some(start + Duration::from_secs(120));
        assert!(!budget.reserve(start + Duration::from_secs(90)));
        assert!(budget.reserve(start + Duration::from_secs(120)));
    }
}
