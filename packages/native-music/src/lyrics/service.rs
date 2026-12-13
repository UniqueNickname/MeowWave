//! Bounded, client-only LRCLIB transport with a process-wide request budget.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use reqwest::Url;
use reqwest::{redirect::Policy, Client, StatusCode};
use tokio::sync::Mutex;

use super::{
    lrclib::LrclibAdapter,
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
    fn delay(&self, now: Instant) -> Duration {
        let retry = self
            .retry_until
            .map_or(Duration::ZERO, |until| until.saturating_duration_since(now));
        let interval = self.requests.back().map_or(Duration::ZERO, |last| {
            INTERVAL.saturating_sub(now.saturating_duration_since(*last))
        });
        let mut active = self
            .requests
            .iter()
            .filter(|time| now.saturating_duration_since(**time) < WINDOW);
        let window = active.next().map_or(Duration::ZERO, |first| {
            if active.count() + 1 >= self.limit {
                WINDOW.saturating_sub(now.saturating_duration_since(*first))
            } else {
                Duration::ZERO
            }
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
    pub async fn request_delay(&self) -> Duration {
        self.budget.lock().await.delay(Instant::now())
    }

    pub async fn resolve(&self, query: &LyricsQuery) -> Result<ResolvedLyrics, LyricsError> {
        let url = self.adapter.request_url(query)?;
        let bytes = self.fetch(url).await?;
        match self.adapter.decode(query, &bytes) {
            Err(LyricsError::LyricsNotFound)
                if query.album.is_some() && query.external_id.is_none() =>
            {
                let mut url = self.adapter.request_url(query)?;
                url.query_pairs_mut()
                    .clear()
                    .append_pair("track_name", &query.title)
                    .append_pair("artist_name", &query.artist);
                let bytes = self.fetch(url).await?;
                self.adapter.decode(query, &bytes)
            }
            result => result,
        }
    }

    async fn fetch(&self, url: Url) -> Result<Vec<u8>, LyricsError> {
        let mut budget = self.budget.lock().await;
        if let Some(last) = budget.requests.back() {
            let wait = INTERVAL.saturating_sub(last.elapsed());
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
        }
        if !budget.reserve(Instant::now()) {
            return Err(LyricsError::LyricsUnavailable);
        }
        let mut response = self
            .http
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| LyricsError::LyricsUnavailable)?;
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
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|length| length > RESPONSE_LIMIT as u64)
        {
            return Err(LyricsError::LyricsUnavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| LyricsError::LyricsUnavailable)?
        {
            if chunk.len() > RESPONSE_LIMIT - bytes.len() {
                return Err(LyricsError::LyricsUnavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_delay_tracks_window_and_retry_after() {
        let start = Instant::now();
        let mut budget = Budget {
            requests: VecDeque::new(),
            retry_until: None,
            limit: 2,
        };
        assert_eq!(budget.delay(start), Duration::ZERO);
        assert!(budget.reserve(start));
        assert_eq!(budget.delay(start), INTERVAL);
        assert!(budget.reserve(start + INTERVAL));
        assert_eq!(budget.delay(start + INTERVAL), WINDOW - INTERVAL);
        assert_eq!(budget.delay(start + WINDOW), Duration::ZERO);
        budget.retry_until = Some(start + Duration::from_secs(120));
        assert_eq!(budget.delay(start + WINDOW), WINDOW);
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
