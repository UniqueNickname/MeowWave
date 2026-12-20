use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};
use std::{collections::VecDeque, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use meowwave_native_music::{
    bandcamp_artwork, khinsider, monochrome_artwork, netease_artwork,
    provider_registry::central::{SourceId, SourceOperation},
};
use reqwest::{redirect::Policy, Url};
use tauri::State;
use tokio::{
    sync::{Mutex, Semaphore},
    time::Instant,
};

use crate::{
    auth::{AuthClient, AuthError},
    library::profile_db::open_database,
};

use super::files;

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
        let request = if netease_artwork::cover_url(url.as_str()).is_some() {
            netease_artwork::thumbnail_url(url)
        } else {
            url
        };
        let mut response = self.http.get(request).send().await.ok()?;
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
        let mime = files::mime(&bytes)?;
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
    if let Some(url) = netease_artwork::cover_url(raw)
        .or_else(|| bandcamp_artwork::cover_url(raw))
        .or_else(|| monochrome_artwork::cover_url(raw))
    {
        return Some(url);
    }
    let url = Url::parse(raw).ok()?;
    if khinsider::artwork_url(&url) {
        return Some(url);
    }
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

pub(crate) fn valid_data_url(value: &str) -> bool {
    files::decode(value).is_some()
}

impl DiscoveryArtwork {
    pub(crate) async fn scoped(
        &self,
        state: &AuthClient,
        scope: &ProfileScope,
        url: Url,
        local_only: bool,
    ) -> Result<Option<String>, AuthError> {
        let key = url.as_str().to_owned();
        #[cfg(windows)]
        let local = crate::library::local_audio::artwork::read(state, scope, &key).await;
        #[cfg(not(windows))]
        let local: Option<Vec<u8>> = None;
        if let Some(bytes) = local {
            hold_profile_scope(state, scope).await?;
            return Ok(files::data_url(&bytes));
        }
        let cached = {
            hold_profile_scope(state, scope).await?;
            let path = scope.path.clone();
            let cache_key = key.clone();
            tauri::async_runtime::spawn_blocking(move || files::cache_read(&path, &cache_key))
                .await
                .ok()
                .flatten()
        };
        if let Some(bytes) = cached {
            hold_profile_scope(state, scope).await?;
            return Ok(files::data_url(&bytes));
        }
        let legacy = {
            hold_profile_scope(state, scope).await?;
            let mut db = open_database(&scope.path).await?;
            let image: Option<String> = sqlx::query_scalar(
                "SELECT display_cover FROM provider_observations WHERE device_id=?
                 AND json_extract(display_metadata,'$.artwork_url')=? AND display_cover IS NOT NULL LIMIT 1",
            )
            .bind(scope.device.to_string())
            .bind(&key)
            .fetch_optional(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
            image.and_then(|value| files::decode(&value))
        };
        if local_only {
            hold_profile_scope(state, scope).await?;
            return Ok(legacy.as_deref().and_then(files::data_url));
        }
        let bytes = match legacy {
            Some(bytes) => Some(bytes),
            None => {
                let source = if netease_artwork::cover_url(url.as_str()).is_some() {
                    SourceId::Netease
                } else if bandcamp_artwork::cover_url(url.as_str()).is_some() {
                    SourceId::Bandcamp
                } else if monochrome_artwork::cover_url(url.as_str()).is_some() {
                    SourceId::Monochrome
                } else if khinsider::artwork_url(&url) {
                    SourceId::Khinsider
                } else {
                    SourceId::Deezer
                };
                if crate::music::central_policy::allows(state, SourceOperation::Artwork, source)
                    .await
                {
                    hold_profile_scope(state, scope).await?;
                    self.get(url).await.and_then(|image| files::decode(&image))
                } else {
                    None
                }
            }
        };
        let Some(bytes) = bytes else {
            hold_profile_scope(state, scope).await?;
            return Ok(None);
        };
        #[cfg(windows)]
        let saved = crate::library::local_audio::artwork::save(state, scope, &key, &bytes).await;
        #[cfg(not(windows))]
        let saved = false;
        let _lease = hold_profile_scope(state, scope).await?;
        if saved {
            super::remove_cached(&scope.path, &key).await;
            // The durable sidecar supersedes the old SQLite image payload.
            let mut db = open_database(&scope.path).await?;
            sqlx::query(
                "UPDATE provider_observations SET display_cover=NULL WHERE device_id=?
                 AND json_extract(display_metadata,'$.artwork_url')=?",
            )
            .bind(scope.device.to_string())
            .bind(&key)
            .execute(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        } else {
            let path = scope.path.clone();
            let cache_key = key;
            let cache_bytes = bytes.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                files::cache_write(&path, &cache_key, &cache_bytes)
            })
            .await;
        }
        Ok(files::data_url(&bytes))
    }
}

#[tauri::command]
pub(crate) async fn discovery_artwork(
    state: State<'_, AuthClient>,
    artwork: State<'_, DiscoveryArtwork>,
    url: String,
    local_only: Option<bool>,
) -> Result<Option<String>, AuthError> {
    let url = trusted(&url).ok_or(AuthError::ValidationFailed)?;
    let scope = profile_scope(&state).await?;
    artwork
        .scoped(&state, &scope, url, local_only.unwrap_or(false))
        .await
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
        assert_eq!(files::mime(&[0xff, 0xd8, 0xff]), Some("image/jpeg"));
        assert_eq!(files::mime(b"<svg></svg>"), None);
    }
}
