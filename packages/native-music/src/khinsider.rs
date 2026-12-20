//! KHInsider soundtracks: stable page identities, public catalog parsing and bounded transport.
//! These primitives do not register a source or make requests on their own.
mod audio;
pub mod catalog;
mod url_policy;

pub use url_policy::{album_page, artwork_url, media_url, search_page, SongPage};

use reqwest::{header, Client, StatusCode, Url};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

use crate::MusicError;
pub use audio::{inspect_track, prepare_track};

pub const HOST: &str = "downloads.khinsider.com";
const MAX_HTML: usize = 2 * 1024 * 1024;

pub struct BrowserlessCatalog {
    client: Client,
    next: Mutex<Instant>,
}

impl BrowserlessCatalog {
    pub fn new(user_agent: &str) -> Result<Self, MusicError> {
        let client = Client::builder()
            .user_agent(user_agent)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| MusicError::ProviderFailed)?;
        Ok(Self {
            client,
            next: Mutex::new(Instant::now()),
        })
    }

    /// The caller must recheck the operation's policy immediately before this call.
    pub async fn get_page(&self, url: Url) -> Result<String, MusicError> {
        if !url_policy::page_allowed(&url) {
            return Err(MusicError::InvalidQuery);
        }
        let delay = {
            let mut next = self.next.lock().map_err(|_| MusicError::ProviderFailed)?;
            let now = Instant::now();
            let turn = now.max(*next);
            let delay = turn - now;
            if delay > Duration::from_secs(2) {
                return Err(MusicError::DiscoveryBusy);
            }
            *next = turn + Duration::from_millis(500);
            delay
        };
        tokio::time::sleep(delay).await;
        let mut response = self.client.get(url).send().await.map_err(network_error)?;
        match response.status() {
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => {
                return Err(MusicError::ProviderUnavailable);
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let seconds = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(30)
                    .clamp(1, 300);
                if let Ok(mut next) = self.next.lock() {
                    *next = Instant::now() + Duration::from_secs(seconds);
                }
                return Err(MusicError::DiscoveryBusy);
            }
            StatusCode::OK => {}
            _ => return Err(MusicError::ProviderFailed),
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_HTML as u64)
        {
            return Err(MusicError::ProviderFailed);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(network_error)? {
            if chunk.len() > MAX_HTML.saturating_sub(bytes.len()) {
                return Err(MusicError::ProviderFailed);
            }
            bytes.extend_from_slice(&chunk);
        }
        String::from_utf8(bytes).map_err(|_| MusicError::ProviderFailed)
    }
}

fn network_error(error: reqwest::Error) -> MusicError {
    if error.is_timeout() {
        MusicError::ProviderTimeout
    } else {
        MusicError::ProviderFailed
    }
}
