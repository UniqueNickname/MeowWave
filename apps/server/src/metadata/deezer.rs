//! Public catalog metadata only; numeric provider IDs never become canonical UUIDs.
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::{
    sync::{Mutex, Semaphore},
    time::Instant,
};

use super::{aliases::SearchAlias, backoff::RequestGate, MetadataError};

mod alias_evidence;
mod artist_evidence;
mod mapping;
mod radio;
mod requests;
mod track_radio;
pub(crate) use alias_evidence::AliasEvidence;
use mapping::{album, artist, track};
pub(crate) use radio::ArtistRadioMetadata;
pub(crate) use track_radio::RadioHit;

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

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ManualReleaseMerge {
    pub release_ids: [String; 2],
    pub retained_title_release_id: String,
    pub revision: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct DiscoveryResult {
    pub artists: Vec<DiscoveryArtist>,
    #[serde(skip)]
    pub(crate) artist_lookup_aliases: std::collections::BTreeMap<String, Vec<String>>,
    pub albums: Vec<DiscoveryAlbum>,
    pub tracks: Vec<DiscoveryTrack>,
    pub partial: bool,
    pub next_offset: Option<u32>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub canonical_artists: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub release_card_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub verified_recording_aliases: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub manual_release_merge_ids: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manual_release_merges: Vec<ManualReleaseMerge>,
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

#[derive(Clone, Debug, Deserialize, Serialize)]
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
            (
                None,
                Some(id),
                Scope::Artist | Scope::Release | Scope::Recording | Scope::RecordingAliases,
            ) if self.offset == 0 && mapping::valid_id(id) => Ok(()),
            _ => Err(MetadataError::Invalid),
        }
    }
}

struct Cached {
    expires: Instant,
    result: DiscoveryResult,
}

pub struct Deezer {
    database: Option<sqlx::SqlitePool>,
    http: Client,
    base: String,
    ytm_base: String,
    ytm_gate: Mutex<RequestGate>,
    deezer_gate: Mutex<RequestGate>,
    cache: Mutex<HashMap<String, Cached>>,
    discovery_flight: super::single_flight::SingleFlight,
    pub(super) alias_flight: super::single_flight::SingleFlight,
    admission: Semaphore,
    next_request: Mutex<Instant>,
}

impl Deezer {
    #[cfg(test)]
    fn new() -> Result<Self, MetadataError> {
        Self::build(None)
    }

    pub(crate) fn with_source_policy(database: sqlx::SqlitePool) -> Result<Self, MetadataError> {
        Self::build(Some(database))
    }

    fn build(database: Option<sqlx::SqlitePool>) -> Result<Self, MetadataError> {
        let http = Client::builder()
            .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .redirect(Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            database,
            http,
            base: BASE.into(),
            ytm_base: "https://music.youtube.com".into(),
            ytm_gate: Mutex::new(RequestGate::for_provider("YouTube Music radio")),
            deezer_gate: Mutex::new(RequestGate::for_provider("Deezer")),
            cache: Mutex::default(),
            discovery_flight: Default::default(),
            alias_flight: Default::default(),
            admission: Semaphore::new(6),
            next_request: Mutex::new(Instant::now()),
        })
    }

    pub(crate) async fn admit_network(
        &self,
        source: super::source::NetworkSource,
    ) -> Result<(), MetadataError> {
        match &self.database {
            Some(database) if source.permitted(database).await => Ok(()),
            #[cfg(test)]
            None => Ok(()),
            _ => Err(MetadataError::Unavailable),
        }
    }

    pub(crate) async fn available_for_background(&self) -> bool {
        self.ready_for_background() && self.admit_network(super::source::DEEZER).await.is_ok()
    }

    async fn cached_discovery(&self, key: &str) -> Option<DiscoveryResult> {
        let mut cache = self.cache.lock().await;
        cache.retain(|_, entry| entry.expires > Instant::now());
        cache.get(key).map(|entry| entry.result.clone())
    }

    pub async fn discover(&self, query: DiscoveryQuery) -> Result<DiscoveryResult, MetadataError> {
        query.validate()?;
        let key = serde_json::to_string(&query).map_err(|_| MetadataError::Invalid)?;
        if let Some(cached) = self.cached_discovery(&key).await {
            return Ok(cached);
        }
        let _refresh = self.discovery_flight.enter(&key).await?;
        if let Some(cached) = self.cached_discovery(&key).await {
            return Ok(cached);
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

    /// Bounded release-only lookup; no top tracks or audio probes.
    pub(crate) async fn recent_artist_releases(
        &self,
        primary: &DiscoveryArtist,
    ) -> Result<Vec<DiscoveryAlbum>, MetadataError> {
        if !mapping::valid_id(&primary.id) {
            return Err(MetadataError::Invalid);
        }
        let path = format!("/artist/{}/albums", primary.id);
        let data = self.get(&path, None, 0, ARTIST_RELEASE_PAGE).await?;
        Ok(unique(
            rows(&data)?
                .iter()
                .filter_map(|row| album(row, Some(primary))),
            |album| &album.id,
        ))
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
