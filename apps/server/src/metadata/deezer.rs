//! Public catalog metadata only; numeric provider IDs never become canonical UUIDs.
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use reqwest::{redirect::Policy, Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    sync::{Mutex, Semaphore},
    time::{sleep_until, Instant},
};

use super::{aliases::SearchAlias, read_json, MetadataError};

mod mapping;
use mapping::{album, artist, track};

const BASE: &str = "https://api.deezer.com";
const MAX_CACHE: usize = 128;
const MAX_OFFSET: u32 = 500;
const TRACK_PAGE: u32 = 25;
const ARTIST_RELEASE_PAGE: u32 = 100;
const ARTIST_RELEASE_LIMIT: u32 = 1000;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiscoveryArtist {
    pub id: String,
    pub name: String,
    pub artwork: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_count: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiscoveryAlbum {
    pub id: String,
    pub title: String,
    pub artist: Option<DiscoveryArtist>,
    pub artwork: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_type: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiscoveryTrack {
    pub id: String,
    pub title: String,
    pub artist: DiscoveryArtist,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contributors: Option<Vec<DiscoveryArtist>>,
    pub album: Option<DiscoveryAlbum>,
    pub duration_ms: u64,
    pub explicit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_aliases: Option<Vec<SearchAlias>>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct DiscoveryResult {
    pub artists: Vec<DiscoveryArtist>,
    pub albums: Vec<DiscoveryAlbum>,
    pub tracks: Vec<DiscoveryTrack>,
    pub partial: bool,
    pub next_offset: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    All,
    Artist,
    Release,
    Recording,
    RecordingAliases,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoveryQuery {
    pub q: Option<String>,
    #[serde(default)]
    pub scope: Scope,
    pub id: Option<String>,
    #[serde(default)]
    pub offset: u32,
}

impl DiscoveryQuery {
    pub(crate) fn validate(&self) -> Result<(), MetadataError> {
        if self.offset > MAX_OFFSET {
            return Err(MetadataError::Invalid);
        }
        match (&self.q, &self.id, self.scope) {
            (Some(q), None, scope)
                if !matches!(scope, Scope::RecordingAliases) && super::phrase(q).is_ok() =>
            {
                Ok(())
            }
            (None, Some(id), Scope::Artist | Scope::Release | Scope::Recording | Scope::RecordingAliases)
                if self.offset == 0 && mapping::valid_id(id) =>
            {
                Ok(())
            }
            _ => Err(MetadataError::Invalid),
        }
    }
}

struct Cached {
    expires: Instant,
    result: DiscoveryResult,
}

pub(crate) struct AliasEvidence {
    pub(crate) track: DiscoveryTrack,
    pub(crate) isrc: Option<String>,
    pub(crate) disc: Option<u64>,
    pub(crate) position: Option<u64>,
    pub(crate) upc: Option<String>,
    pub(crate) track_count: Option<u64>,
}

pub struct Deezer {
    http: Client,
    base: String,
    cache: Mutex<HashMap<String, Cached>>,
    admission: Semaphore,
    next_request: Mutex<Instant>,
}

impl Deezer {
    pub fn new() -> Result<Self, MetadataError> {
        let http = Client::builder()
            .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .redirect(Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            http,
            base: BASE.into(),
            cache: Mutex::default(),
            admission: Semaphore::new(6),
            next_request: Mutex::new(Instant::now()),
        })
    }

    pub async fn discover(&self, query: DiscoveryQuery) -> Result<DiscoveryResult, MetadataError> {
        query.validate()?;
        let key = serde_json::to_string(&query).map_err(|_| MetadataError::Invalid)?;
        {
            let mut cache = self.cache.lock().await;
            cache.retain(|_, entry| entry.expires > Instant::now());
            if let Some(entry) = cache.get(&key) {
                return Ok(entry.result.clone());
            }
        }
        let result = if let Some(id) = query.id.as_deref() {
            match query.scope {
                Scope::Artist => self.artist_page(id).await?,
                Scope::Release => self.album_page(id).await?,
                Scope::Recording => self.recording_page(id).await?,
                _ => return Err(MetadataError::Invalid),
            }
        } else {
            self.search(&query).await?
        };
        // Do not cache failures or raw provider payloads (including preview URLs).
        if !result.partial {
            let mut cache = self.cache.lock().await;
            if cache.len() >= MAX_CACHE {
                if let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires)
                    .map(|(key, _)| key.clone())
                {
                    cache.remove(&oldest);
                }
            }
            let empty =
                result.tracks.is_empty() && result.artists.is_empty() && result.albums.is_empty();
            cache.insert(
                key,
                Cached {
                    expires: Instant::now() + Duration::from_secs(if empty { 30 } else { 300 }),
                    result: result.clone(),
                },
            );
        }
        Ok(result)
    }

    async fn get(
        &self,
        path: &str,
        query: Option<&str>,
        offset: u32,
        limit: u32,
    ) -> Result<Value, MetadataError> {
        let _permit = self
            .admission
            .try_acquire()
            .map_err(|_| MetadataError::Busy)?;
        {
            let mut next = self.next_request.lock().await;
            if *next > Instant::now() + Duration::from_secs(2) {
                return Err(MetadataError::RateLimited);
            }
            sleep_until(*next).await;
            *next = Instant::now() + Duration::from_millis(300);
        }
        let url =
            Url::parse(&format!("{}{path}", self.base)).map_err(|_| MetadataError::Invalid)?;
        let mut request = self
            .http
            .get(url)
            .query(&[("index", offset), ("limit", limit)]);
        if let Some(query) = query {
            request = request.query(&[("q", query)]);
        }
        let response = request.send().await.map_err(|error| {
            super::log_transport("Deezer", &error);
            MetadataError::Unavailable
        })?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            eprintln!("Deezer: upstream HTTP 429");
            self.cooldown().await;
            return Err(MetadataError::RateLimited);
        }
        if !response.status().is_success() {
            eprintln!("Deezer: upstream HTTP {}", response.status());
            return Err(MetadataError::Unavailable);
        }
        let data: Value = read_json(response).await?;
        if let Some(error) = data.get("error") {
            let code = error.get("code").and_then(Value::as_u64);
            eprintln!("Deezer: upstream API error code {code:?}");
            if matches!(code, Some(4 | 700)) {
                self.cooldown().await;
                return Err(MetadataError::RateLimited);
            }
            return Err(MetadataError::Unavailable);
        }
        Ok(data)
    }

    async fn cooldown(&self) {
        let mut next = self.next_request.lock().await;
        *next = Instant::now() + Duration::from_secs(5);
    }

    async fn search(&self, query: &DiscoveryQuery) -> Result<DiscoveryResult, MetadataError> {
        let q = query.q.as_deref().ok_or(MetadataError::Invalid)?.trim();
        let artists = query.offset == 0 && matches!(query.scope, Scope::All | Scope::Artist);
        let albums = query.offset == 0 && matches!(query.scope, Scope::All | Scope::Release);
        let tracks = matches!(query.scope, Scope::All | Scope::Recording);
        let (a, b, c) = tokio::join!(
            self.optional_search(artists, "/search/artist", q, 0, 12),
            self.optional_search(albums, "/search/album", q, 0, 12),
            self.optional_search(tracks, "/search/track", q, query.offset, TRACK_PAGE),
        );
        let mut result = DiscoveryResult::default();
        let mut successes = 0;
        if let Some(data) = consume(a, &mut result.partial, &mut successes) {
            result.artists = unique(rows(&data)?.iter().filter_map(artist), |a| &a.id);
        }
        if let Some(data) = consume(b, &mut result.partial, &mut successes) {
            result.albums = unique(rows(&data)?.iter().filter_map(|v| album(v, None)), |a| {
                &a.id
            });
        }
        if let Some(data) = consume(c, &mut result.partial, &mut successes) {
            result.tracks = unique(rows(&data)?.iter().filter_map(|v| track(v, None)), |t| {
                &t.id
            });
            let next = query.offset + TRACK_PAGE;
            if next <= MAX_OFFSET && data.get("next").and_then(Value::as_str).is_some() {
                result.next_offset = Some(next);
            }
        }
        if successes == 0 {
            return Err(MetadataError::Unavailable);
        }
        Ok(result)
    }

    async fn optional_search(
        &self,
        enabled: bool,
        path: &str,
        query: &str,
        offset: u32,
        limit: u32,
    ) -> Option<Result<Value, MetadataError>> {
        if enabled {
            Some(self.get(path, Some(query), offset, limit).await)
        } else {
            None
        }
    }

    pub async fn artist_identity(&self, id: &str) -> Result<DiscoveryArtist, MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let value = self.get(&format!("/artist/{id}"), None, 0, 1).await?;
        let result = artist(&value).ok_or(MetadataError::InvalidResponse)?;
        if result.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        Ok(result)
    }

    async fn artist_page(&self, id: &str) -> Result<DiscoveryResult, MetadataError> {
        let artist_path = format!("/artist/{id}");
        let albums_path = format!("/artist/{id}/albums");
        let tracks_path = format!("/artist/{id}/top");
        let (a, b, c) = tokio::join!(
            self.get(&artist_path, None, 0, 1),
            self.get(&albums_path, None, 0, ARTIST_RELEASE_PAGE),
            self.get(&tracks_path, None, 0, 10),
        );
        let primary = artist(&a?).ok_or(MetadataError::InvalidResponse)?;
        if primary.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        let mut result = DiscoveryResult::default();
        let mut successes = 0;
        if let Some(data) = consume(Some(b), &mut result.partial, &mut successes) {
            let mut releases = rows(&data)?
                .iter()
                .filter_map(|v| album(v, Some(&primary)))
                .collect::<Vec<_>>();
            let mut more = data.get("next").and_then(Value::as_str).is_some();
            let mut offset = ARTIST_RELEASE_PAGE;
            while more && offset < ARTIST_RELEASE_LIMIT {
                match self
                    .get(&albums_path, None, offset, ARTIST_RELEASE_PAGE)
                    .await
                {
                    Ok(page) => {
                        releases
                            .extend(rows(&page)?.iter().filter_map(|v| album(v, Some(&primary))));
                        more = page.get("next").and_then(Value::as_str).is_some();
                        offset += ARTIST_RELEASE_PAGE;
                    }
                    Err(_) => break,
                }
            }
            result.partial |= more;
            result.albums = unique(releases.into_iter(), |a| &a.id);
        }
        if let Some(data) = consume(Some(c), &mut result.partial, &mut successes) {
            result.tracks = unique(rows(&data)?.iter().filter_map(|v| track(v, None)), |t| {
                &t.id
            });
        }
        result.tracks.truncate(10);
        result.artists.push(primary);
        Ok(result)
    }

    async fn recording_page(&self, id: &str) -> Result<DiscoveryResult, MetadataError> {
        let data = self.get(&format!("/track/{id}"), None, 0, 1).await?;
        let mut primary = track(&data, None).ok_or(MetadataError::InvalidResponse)?;
        if primary.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        if primary.artist.artwork.is_none() {
            let path = format!("/artist/{}", primary.artist.id);
            if let Some(detail) = self
                .get(&path, None, 0, 1)
                .await
                .ok()
                .and_then(|value| artist(&value))
                .filter(|detail| detail.id == primary.artist.id)
            {
                primary.artist = detail;
            }
        }
        let mut artists = vec![primary.artist.clone()];
        if let Some(contributors) = data.get("contributors").and_then(Value::as_array) {
            artists.extend(contributors.iter().take(50).filter_map(artist));
        }
        Ok(DiscoveryResult {
            artists: unique(artists.into_iter(), |artist| &artist.id),
            albums: primary.album.iter().cloned().collect(),
            tracks: vec![primary],
            ..Default::default()
        })
    }

    pub(super) fn metadata_http(&self) -> &Client {
        &self.http
    }

    pub(crate) async fn alias_evidence(&self, id: &str) -> Result<AliasEvidence, MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let data = self.get(&format!("/track/{id}"), None, 0, 1).await?;
        let track = track(&data, None).ok_or(MetadataError::InvalidResponse)?;
        if track.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        let mut upc = None;
        let mut track_count = None;
        if let Some(album) = &track.album {
            if let Ok(value) = self.get(&format!("/album/{}", album.id), None, 0, 1).await {
                if mapping::album(&value, None).is_some_and(|item| item.id == album.id) {
                    upc = value.get("upc").and_then(Value::as_str)
                        .filter(|value| matches!(value.len(), 12 | 13 | 14) && value.bytes().all(|byte| byte.is_ascii_digit()))
                        .map(str::to_owned);
                    track_count = value.get("nb_tracks").and_then(Value::as_u64).filter(|count| *count > 0);
                }
            }
        }
        Ok(AliasEvidence {
            track,
            isrc: data.get("isrc").and_then(Value::as_str).map(str::to_owned),
            disc: data.get("disk_number").and_then(Value::as_u64).filter(|value| *value > 0),
            position: data.get("track_position").and_then(Value::as_u64).filter(|value| *value > 0),
            upc,
            track_count,
        })
    }

    pub async fn album_identity(&self, id: &str) -> Result<DiscoveryAlbum, MetadataError> {
        if !mapping::valid_id(id) {
            return Err(MetadataError::Invalid);
        }
        let value = self.get(&format!("/album/{id}"), None, 0, 1).await?;
        let result = album(&value, None).ok_or(MetadataError::InvalidResponse)?;
        if result.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        Ok(result)
    }

    async fn album_page(&self, id: &str) -> Result<DiscoveryResult, MetadataError> {
        let album_path = format!("/album/{id}");
        let tracks_path = format!("/album/{id}/tracks");
        let (a, b) = tokio::join!(
            self.get(&album_path, None, 0, 1),
            self.get(&tracks_path, None, 0, 100),
        );
        let primary = album(&a?, None).ok_or(MetadataError::InvalidResponse)?;
        if primary.id != id {
            return Err(MetadataError::InvalidResponse);
        }
        let data = b?;
        let mut tracks = rows(&data)?
            .iter()
            .filter_map(|v| track(v, Some(&primary)))
            .collect::<Vec<_>>();
        let mut partial = data.get("next").and_then(Value::as_str).is_some();
        // Keep the track order, including repeated positions. Bound long collections.
        if partial {
            for offset in [100, 200, 300, 400, 500] {
                match self
                    .get(&format!("/album/{id}/tracks"), None, offset, 100)
                    .await
                {
                    Ok(page) => {
                        tracks.extend(rows(&page)?.iter().filter_map(|v| track(v, Some(&primary))));
                        partial = page.get("next").and_then(Value::as_str).is_some();
                        if !partial {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        Ok(DiscoveryResult {
            albums: vec![primary],
            tracks,
            partial,
            ..Default::default()
        })
    }
}

fn rows(value: &Value) -> Result<&[Value], MetadataError> {
    value
        .get("data")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or(MetadataError::InvalidResponse)
}

fn consume(
    value: Option<Result<Value, MetadataError>>,
    partial: &mut bool,
    successes: &mut usize,
) -> Option<Value> {
    match value {
        Some(Ok(value)) => {
            *successes += 1;
            Some(value)
        }
        Some(Err(_)) => {
            *partial = true;
            None
        }
        None => None,
    }
}

fn unique<T>(items: impl Iterator<Item = T>, key: impl Fn(&T) -> &String) -> Vec<T> {
    let mut seen = HashSet::new();
    items
        .filter(|item| seen.insert(key(item).clone()))
        .collect()
}

#[cfg(test)]
mod tests;
