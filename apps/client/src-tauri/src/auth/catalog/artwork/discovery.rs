use std::{collections::VecDeque, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{redirect::Policy, Url};
use tauri::State;
use tokio::{
    sync::{Mutex, Semaphore},
    time::Instant,
};

use crate::auth::{AuthClient, AuthError};

const LIMIT: usize = 512 * 1024;
const TTL: Duration = Duration::from_secs(3600);

struct Entry {
    url: String,
    image: String,
    expires: Instant,
}

pub(crate) struct DiscoveryArtwork {
    http: reqwest::Client,
    entries: Mutex<VecDeque<Entry>>,
    permits: Semaphore,
}

impl DiscoveryArtwork {
    pub(crate) fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: reqwest::Client::builder()
                .https_only(true)
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(4))
                .timeout(Duration::from_secs(8))
                .build()?,
            entries: Mutex::default(),
            permits: Semaphore::new(4),
        })
    }

    async fn cached(&self, url: &str) -> Option<String> {
        let mut entries = self.entries.lock().await;
        entries.retain(|entry| entry.expires > Instant::now());
        let index = entries.iter().position(|entry| entry.url == url)?;
        let entry = entries.remove(index)?;
        let image = entry.image.clone();
        entries.push_back(entry);
        Some(image)
    }

    pub(crate) async fn get(&self, url: Url) -> Option<String> {
        let key = url.as_str().to_owned();
        if let Some(image) = self.cached(&key).await {
            return Some(image);
        }
        let _permit = self.permits.acquire().await.ok()?;
        if let Some(image) = self.cached(&key).await {
            return Some(image);
        }
        let mut response = self.http.get(url).send().await.ok()?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|size| size > LIMIT as u64)
        {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if chunk.len() > LIMIT.saturating_sub(bytes.len()) {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let mime = image_type(&bytes)?;
        let image = format!("data:{mime};base64,{}", STANDARD.encode(bytes));
        let mut entries = self.entries.lock().await;
        entries.retain(|entry| entry.url != key && entry.expires > Instant::now());
        while entries.len() >= 64 {
            entries.pop_front();
        }
        entries.push_back(Entry {
            url: key,
            image: image.clone(),
            expires: Instant::now() + TTL,
        });
        Some(image)
    }
}

pub(crate) fn trusted(raw: &str) -> Option<Url> {
    if raw.len() > 1024 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("cdn-images.dzcdn.net")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/images/")
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub(crate) fn valid_data_url(value: &str) -> bool {
    if value.len() > 700_000 {
        return false;
    }
    let Some((prefix, encoded)) = value.split_once(";base64,") else {
        return false;
    };
    let Ok(bytes) = STANDARD.decode(encoded) else {
        return false;
    };
    bytes.len() <= LIMIT
        && image_type(&bytes).is_some_and(|mime| prefix.strip_prefix("data:") == Some(mime))
}

#[tauri::command]
pub(crate) async fn discovery_artwork(
    state: State<'_, AuthClient>,
    artwork: State<'_, DiscoveryArtwork>,
    url: String,
) -> Result<Option<String>, AuthError> {
    let url = trusted(&url).ok_or(AuthError::ValidationFailed)?;
    let (origin, user, device) = {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        (session.origin.clone(), session.user.id, session.device)
    };
    let image = artwork.get(url).await;
    let current = state.session.lock().await;
    if !current.as_ref().is_some_and(|session| {
        session.origin == origin && session.user.id == user && session.device == device
    }) {
        return Err(AuthError::AuthSessionExpired);
    }
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_requests_to_public_image_cdn_and_raster_images() {
        assert!(trusted("https://cdn-images.dzcdn.net/images/cover/abc/250x250.jpg").is_some());
        for url in [
            "http://cdn-images.dzcdn.net/images/cover/a.jpg",
            "https://cdn-images.dzcdn.net.evil.invalid/images/a.jpg",
            "https://cdn-images.dzcdn.net:8443/images/a.jpg",
            "https://cdn-images.dzcdn.net/api/a",
            "https://127.0.0.1/images/a.jpg",
        ] {
            assert!(trusted(url).is_none());
        }
        assert_eq!(image_type(&[0xff, 0xd8, 0xff]), Some("image/jpeg"));
        assert_eq!(image_type(b"<svg></svg>"), None);
    }
}
