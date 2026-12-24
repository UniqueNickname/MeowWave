//! Anonymous, read-only NetEase metadata. The server never resolves media URLs.
use std::{collections::HashMap, time::Duration};

use meowwave_native_music::discovery_id::Entity;
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use sqlx::SqlitePool;
use tokio::{
    sync::{Mutex, Semaphore},
    time::{sleep_until, Instant},
};

use super::{
    backoff::RequestGate,
    deezer::{DiscoveryQuery, DiscoveryResult, Scope},
    single_flight::SingleFlight,
    source::{NetworkSource, NETEASE, NETEASE_ARTWORK},
    MetadataError,
};

mod artist_evidence;
mod artwork;
mod import_artist;
mod mapping;
#[cfg(test)]
mod tests;

const BASE: &str = "https://music.163.com/";
const PAGE: u32 = 25;
const MAX_OFFSET: u32 = 500;
const MAX_CACHE: usize = 128;

pub(crate) struct Netease {
    db: SqlitePool,
    client: Client,
    base: Url,
    gate: Mutex<RequestGate>,
    slots: Semaphore,
    flight: SingleFlight,
    cache: Mutex<HashMap<String, (Instant, DiscoveryResult)>>,
    #[cfg(test)]
    json_fixture: Option<super::JsonProviderFixture>,
}

pub(crate) fn entity(scope: Scope) -> Option<Entity> {
    match scope {
        Scope::Artist => Some(Entity::Artist),
        Scope::Release => Some(Entity::Album),
        Scope::Recording | Scope::RecordingAliases => Some(Entity::Track),
        Scope::All => None,
    }
}

impl Netease {
    pub(crate) fn new(db: SqlitePool) -> Result<Self, MetadataError> {
        Self::build(
            db,
            Url::parse(BASE).map_err(|_| MetadataError::Invalid)?,
            true,
        )
    }

    #[cfg(test)]
    pub(crate) fn for_local_test(db: SqlitePool, address: std::net::SocketAddr) -> Self {
        Self::build(
            db,
            Url::parse(&format!("http://{address}/")).unwrap(),
            false,
        )
        .unwrap()
    }

    #[cfg(test)]
    pub(crate) fn for_json_fixture(db: SqlitePool, fixture: super::JsonProviderFixture) -> Self {
        let mut provider =
            Self::build(db, Url::parse("https://fixture.invalid/").unwrap(), true).unwrap();
        provider.json_fixture = Some(fixture);
        provider
    }

    fn build(db: SqlitePool, base: Url, tls: bool) -> Result<Self, MetadataError> {
        let client = meowwave_native_music::http_builder()
            .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(tls)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(7))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            db,
            client,
            base,
            gate: Mutex::new(RequestGate::for_provider("NetEase metadata")),
            slots: Semaphore::new(6),
            flight: SingleFlight::default(),
            cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            json_fixture: None,
        })
    }

    async fn request(
        &self,
        path: &str,
        parameters: &[(&str, &str)],
    ) -> Result<Value, MetadataError> {
        self.request_as(path, parameters, NETEASE).await
    }

    async fn request_as(
        &self,
        path: &str,
        parameters: &[(&str, &str)],
        source: NetworkSource,
    ) -> Result<Value, MetadataError> {
        #[cfg(test)]
        if let Some(fixture) = &self.json_fixture {
            if !source.permitted(&self.db).await {
                return Err(MetadataError::Unavailable);
            }
            return fixture(path);
        }
        let _permit = self.slots.try_acquire().map_err(|_| MetadataError::Busy)?;
        {
            let mut gate = self.gate.lock().await;
            if gate.blocked() {
                return Err(MetadataError::RateLimited);
            }
            sleep_until(gate.next).await;
            gate.next = Instant::now() + Duration::from_millis(250);
        }
        if !source.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        let url = self.base.join(path).map_err(|_| MetadataError::Invalid)?;
        let response = match self.client.get(url).query(parameters).send().await {
            Ok(response) => response,
            Err(_) => {
                self.gate
                    .lock()
                    .await
                    .failure("network request failed", None);
                return Err(MetadataError::Unavailable);
            }
        };
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            let retry = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .map(|seconds| seconds.clamp(1, 300));
            self.gate.lock().await.failure("HTTP 429", retry);
            return Err(MetadataError::RateLimited);
        }
        // An absent exact page does not make the rest of the catalog unavailable.
        if response.status() == StatusCode::NOT_FOUND {
            return Err(MetadataError::Unavailable);
        }
        if response.status() != StatusCode::OK {
            self.gate
                .lock()
                .await
                .failure("upstream refused metadata", None);
            return Err(MetadataError::Unavailable);
        }
        let value: Value = super::read_json(response).await?;
        match value.get("code").and_then(Value::as_i64) {
            Some(200) => {
                let mut gate = self.gate.lock().await;
                if !gate.blocked() {
                    gate.success();
                }
                Ok(value)
            }
            Some(429) => {
                self.gate.lock().await.failure("upstream rate limit", None);
                Err(MetadataError::RateLimited)
            }
            _ => {
                self.gate
                    .lock()
                    .await
                    .failure("upstream refused metadata", None);
                Err(MetadataError::Unavailable)
            }
        }
    }

    async fn cached(&self, key: &str) -> Option<DiscoveryResult> {
        self.cache
            .lock()
            .await
            .get(key)
            .filter(|(expires, _)| *expires > Instant::now())
            .map(|(_, data)| data.clone())
    }

    pub(crate) async fn discover(
        &self,
        query: &DiscoveryQuery,
    ) -> Result<DiscoveryResult, MetadataError> {
        let include_artwork = NETEASE_ARTWORK.permitted(&self.db).await;
        let key =
            serde_json::to_string(&(query, include_artwork)).map_err(|_| MetadataError::Invalid)?;
        if let Some(data) = self.cached(&key).await {
            return Ok(data);
        }
        let _guard = self.flight.enter(&key).await?;
        if let Some(data) = self.cached(&key).await {
            return Ok(data);
        }
        let mut data = if let Some(id) = query.id.as_deref() {
            if query.q.is_some() || query.offset != 0 {
                return Err(MetadataError::Invalid);
            }
            let kind = entity(query.scope).ok_or(MetadataError::Invalid)?;
            let number = kind.netease_number(id).ok_or(MetadataError::Invalid)?;
            self.page(kind, number, false).await?
        } else {
            query.validate()?;
            self.search(query).await?
        };
        if !include_artwork {
            artwork::strip(&mut data);
        } else if query.id.is_none() {
            let _ =
                tokio::time::timeout(Duration::from_millis(2500), self.enrich_covers(&mut data))
                    .await;
        }
        if !data.partial {
            let mut cache = self.cache.lock().await;
            if cache.len() >= MAX_CACHE {
                if let Some(old) = cache
                    .iter()
                    .min_by_key(|(_, (expiry, _))| *expiry)
                    .map(|(key, _)| key.clone())
                {
                    cache.remove(&old);
                }
            }
            let empty = data.artists.is_empty() && data.albums.is_empty() && data.tracks.is_empty();
            cache.insert(
                key,
                (
                    Instant::now()
                        + Duration::from_secs(if empty {
                            30
                        } else if query.id.is_some() && matches!(query.scope, Scope::Artist) {
                            60
                        } else {
                            300
                        }),
                    data.clone(),
                ),
            );
        }
        Ok(data)
    }

    async fn search_kind(
        &self,
        query: &str,
        kind: Entity,
        offset: u32,
    ) -> Result<Value, MetadataError> {
        let kind = match kind {
            Entity::Track => "1",
            Entity::Album => "10",
            Entity::Artist => "100",
        };
        let data = self
            .request(
                "api/search/get",
                &[
                    ("s", query),
                    ("type", kind),
                    ("offset", &offset.to_string()),
                    ("limit", "25"),
                ],
            )
            .await?;
        data.get("result")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or(MetadataError::InvalidResponse)
    }

    async fn search(&self, query: &DiscoveryQuery) -> Result<DiscoveryResult, MetadataError> {
        let q = query.q.as_deref().ok_or(MetadataError::Invalid)?.trim();
        let offset = query.offset;
        let browse = |kind, supported| async move {
            if supported {
                Some(self.search_kind(q, kind, offset).await)
            } else {
                None
            }
        };
        let (artists, albums, tracks) = tokio::join!(
            browse(
                Entity::Artist,
                matches!(query.scope, Scope::Artist)
                    || (offset == 0 && matches!(query.scope, Scope::All))
            ),
            browse(
                Entity::Album,
                matches!(query.scope, Scope::Release)
                    || (offset == 0 && matches!(query.scope, Scope::All))
            ),
            browse(
                Entity::Track,
                matches!(query.scope, Scope::All | Scope::Recording)
            )
        );
        let mut result = DiscoveryResult::default();
        let mut successes = 0;
        for (kind, response) in [
            (Entity::Artist, artists),
            (Entity::Album, albums),
            (Entity::Track, tracks),
        ] {
            let Some(response) = response else { continue };
            let Ok(data) = response else {
                result.partial = true;
                continue;
            };
            successes += 1;
            let (key, count) = match kind {
                Entity::Artist => ("artists", "artistCount"),
                Entity::Album => ("albums", "albumCount"),
                Entity::Track => ("songs", "songCount"),
            };
            let rows = mapping::rows(&data, key);
            match kind {
                Entity::Artist => {
                    result.artists = mapping::unique(
                        rows.filter_map(|row| {
                            let artist = mapping::artist(row)?;
                            let aliases = mapping::artist_aliases(row);
                            if !aliases.is_empty() {
                                result
                                    .artist_lookup_aliases
                                    .insert(artist.id.clone(), aliases);
                            }
                            Some(artist)
                        }),
                        |v| &v.id,
                    )
                }
                Entity::Album => {
                    result.albums = mapping::unique(rows.filter_map(mapping::album), |v| &v.id)
                }
                Entity::Track => {
                    result.tracks = mapping::unique(rows.filter_map(mapping::track), |v| &v.id)
                }
            }
            let next = offset + PAGE;
            if next <= MAX_OFFSET
                && (data["hasMore"].as_bool() == Some(true)
                    || data[count]
                        .as_u64()
                        .is_some_and(|count| count > u64::from(next)))
            {
                result.next_offset = Some(next);
            }
        }
        if successes == 0 {
            Err(MetadataError::Unavailable)
        } else {
            Ok(result)
        }
    }

    async fn page(
        &self,
        kind: Entity,
        id: u64,
        exhaustive: bool,
    ) -> Result<DiscoveryResult, MetadataError> {
        let mut result = DiscoveryResult::default();
        match kind {
            Entity::Track => {
                let id_text = id.to_string();
                let data = self
                    .request(
                        "api/song/detail/",
                        &[("id", &id_text), ("ids", &format!("[{id}]"))],
                    )
                    .await?;
                result.tracks = mapping::rows(&data, "songs")
                    .filter(|v| v["id"].as_u64() == Some(id))
                    .filter_map(mapping::track)
                    .take(1)
                    .collect();
            }
            Entity::Album => {
                let data = self.request(&format!("api/v1/album/{id}"), &[]).await?;
                if data["album"]["id"].as_u64() != Some(id) {
                    return Ok(result);
                }
                let album = mapping::album(&data["album"]).ok_or(MetadataError::InvalidResponse)?;
                result.tracks = mapping::unique(
                    mapping::rows(&data, "songs")
                        .filter_map(mapping::track)
                        .filter(|v| v.album.as_ref().is_some_and(|a| a.id == album.id)),
                    |v| &v.id,
                );
                result.partial = data["album"]["size"]
                    .as_u64()
                    .is_some_and(|count| count > result.tracks.len() as u64);
                for track in &mut result.tracks {
                    if let Some(edition) = &mut track.album {
                        edition.artwork.clone_from(&album.artwork);
                    }
                }
                result.albums.push(album);
            }
            Entity::Artist => {
                let data = self.request(&format!("api/artist/{id}"), &[]).await?;
                if data["artist"]["id"].as_u64() != Some(id) {
                    return Ok(result);
                }
                let artist =
                    mapping::artist(&data["artist"]).ok_or(MetadataError::InvalidResponse)?;
                result.tracks = mapping::unique(
                    mapping::rows(&data, "hotSongs")
                        .filter_map(mapping::track)
                        .filter(|v| {
                            v.contributors.as_ref().is_some_and(|credits| {
                                credits.iter().any(|credit| credit.id == artist.id)
                            })
                        }),
                    |v| &v.id,
                );
                let albums = self.search_kind(&artist.name, Entity::Album, 0).await;
                result.partial = albums.is_err();
                result.albums = mapping::unique(
                    albums
                        .as_ref()
                        .ok()
                        .into_iter()
                        .flat_map(|data| mapping::rows(data, "albums"))
                        .filter_map(|row| mapping::album_for_artist(row, &artist))
                        .filter(|v| {
                            v.artist
                                .as_ref()
                                .is_some_and(|credit| credit.id == artist.id)
                        })
                        .chain(mapping::rows(&data, "hotSongs").filter_map(|row| {
                            let track = mapping::track(row)?;
                            if !track
                                .contributors
                                .as_ref()?
                                .iter()
                                .any(|credit| credit.id == artist.id)
                            {
                                return None;
                            }
                            mapping::album_for_artist(&row["album"], &artist)
                                .or_else(|| mapping::album_for_artist(&row["al"], &artist))
                                .filter(|album| album.artist.is_some())
                                .or(track.album)
                        })),
                    |v| &v.id,
                );
                if exhaustive {
                    self.extend_artist_albums(&artist, &albums, &mut result)
                        .await;
                }
                result.artists.push(artist);
            }
        }
        Ok(result)
    }
}
