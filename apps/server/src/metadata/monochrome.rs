//! Only the unauthenticated public metadata and image contract is supported.
mod artist_evidence;
mod projection;
#[cfg(test)]
mod tests;

use super::{
    backoff::RequestGate,
    deezer::{DiscoveryAlbum, DiscoveryQuery, DiscoveryResult, Scope},
    source::{MONOCHROME, MONOCHROME_ARTWORK},
    MetadataError,
};
use meowwave_native_music::{discovery_id::Entity, monochrome_artwork::HOST};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use sqlx::SqlitePool;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Duration,
};
use tokio::{
    sync::{Mutex, Semaphore},
    time::{sleep_until, Instant},
};

const MAX_JSON: usize = 1024 * 1024;
const SEARCH_LIMIT: &str = "12";

enum Route<'a> {
    Artists(&'a str),
    Releases(&'a str),
    Tracks(&'a str),
    Artist(u64),
    Release(u64),
}

impl Route<'_> {
    fn url(&self, base: &Url) -> Result<Url, MetadataError> {
        use Route::{Artist, Artists, Release, Releases, Tracks};
        let (path, query) = match self {
            Artists(text) => ("search/artists".to_owned(), Some(text)),
            Releases(text) => ("search/releases".to_owned(), Some(text)),
            Tracks(text) => ("search/tracks".to_owned(), Some(text)),
            Artist(id) => (format!("artists/{id}"), None),
            Release(id) => (format!("releases/{id}"), None),
        };
        let mut url = base.join(&path).map_err(|_| MetadataError::Invalid)?;
        if let Some(text) = query {
            url.query_pairs_mut()
                .append_pair("q", text)
                .append_pair("limit", SEARCH_LIMIT);
        }
        Ok(url)
    }
}

pub(crate) struct Monochrome {
    db: SqlitePool,
    client: Client,
    base: Url,
    gate: Mutex<RequestGate>,
    slots: Semaphore,
    rename_attempts: Mutex<HashMap<u64, Instant>>,
    #[cfg(test)]
    json_fixture: Option<super::JsonProviderFixture>,
}

impl Monochrome {
    pub(crate) fn new(db: SqlitePool) -> Result<Self, MetadataError> {
        let origin =
            Url::parse(&format!("https://{HOST}/default/")).map_err(|_| MetadataError::Invalid)?;
        Self::build(db, origin, true)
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
        let client = Client::builder()
            .https_only(tls)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(6))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            db,
            client,
            base,
            gate: Mutex::new(RequestGate::for_provider("Monochrome")),
            slots: Semaphore::new(4),
            rename_attempts: Mutex::default(),
            #[cfg(test)]
            json_fixture: None,
        })
    }

    async fn request(
        &self,
        route: Route<'_>,
        operation: super::source::NetworkSource,
    ) -> Result<Value, MetadataError> {
        #[cfg(test)]
        if let Some(fixture) = &self.json_fixture {
            if !operation.permitted(&self.db).await {
                return Err(MetadataError::Unavailable);
            }
            return fixture(route.url(&self.base)?.path());
        }
        let _permit = self.slots.try_acquire().map_err(|_| MetadataError::Busy)?;
        {
            let mut gate = self.gate.lock().await;
            if let Some(seconds) = gate.retry_after() {
                return Err(MetadataError::RetryAfter(seconds));
            }
            sleep_until(gate.next).await;
            gate.next = Instant::now() + Duration::from_millis(250);
        }
        if !operation.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        let mut response = self
            .client
            .get(route.url(&self.base)?)
            .send()
            .await
            .map_err(|_| MetadataError::Unavailable)?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS || response.status().is_server_error()
        {
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()?.parse::<u64>().ok());
            if response.status().is_server_error() && delay.is_none() {
                return Err(MetadataError::Unavailable);
            }
            let mut gate = self.gate.lock().await;
            gate.failure("Monochrome unavailable", delay);
            return Err(MetadataError::RetryAfter(gate.retry_after().unwrap_or(30)));
        }
        // Do not retry refusals or follow redirects to alternative origins.
        if response.status() != StatusCode::OK {
            return Err(MetadataError::Unavailable);
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_JSON as u64)
        {
            return Err(MetadataError::InvalidResponse);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| MetadataError::Unavailable)?
        {
            if chunk.len() > MAX_JSON - bytes.len() {
                return Err(MetadataError::InvalidResponse);
            }
            bytes.extend_from_slice(&chunk);
        }
        let json = serde_json::from_slice(&bytes).map_err(|_| MetadataError::InvalidResponse)?;
        self.gate.lock().await.success();
        Ok(json)
    }

    async fn release_value(
        &self,
        id: u64,
        operation: super::source::NetworkSource,
    ) -> Result<Value, MetadataError> {
        let row = self.request(Route::Release(id), operation).await?;
        (projection::id(&row, "releaseId") == Some(id))
            .then_some(row)
            .ok_or(MetadataError::InvalidResponse)
    }

    async fn artist_value(&self, id: u64) -> Result<Value, MetadataError> {
        let row = self.request(Route::Artist(id), MONOCHROME).await?;
        (projection::id(&row, "artistId") == Some(id))
            .then_some(row)
            .ok_or(MetadataError::InvalidResponse)
    }

    pub(crate) async fn cover(&self, release: u64) -> Option<Url> {
        let data = self.release_value(release, MONOCHROME_ARTWORK).await.ok()?;
        meowwave_native_music::monochrome_artwork::cover_url(data["artwork"].as_str()?)
    }

    pub(crate) async fn track_release(&self, track: u64) -> Result<Option<u64>, MetadataError> {
        let cached: Option<String> =
            sqlx::query_scalar("SELECT release_id FROM monochrome_track_releases WHERE track_id=?")
                .bind(track.to_string())
                .fetch_optional(&self.db)
                .await?;
        Ok(cached.and_then(|number| number.parse().ok()))
    }

    pub(crate) async fn cached_recording_isrc(
        &self,
        id: &str,
    ) -> Result<Option<String>, MetadataError> {
        let id = Entity::Track
            .monochrome_number(id)
            .ok_or(MetadataError::Invalid)?;
        let code = sqlx::query_scalar::<_, Option<String>>(
            "SELECT isrc FROM monochrome_track_releases WHERE track_id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.db)
        .await?
        .flatten()
        .filter(|code| crate::catalog::artist_evidence::valid_isrc(code));
        Ok(code)
    }

    async fn remember(&self, id: u64, release: u64, row: &Value) -> Result<(), MetadataError> {
        sqlx::query("INSERT INTO monochrome_track_releases(track_id,release_id,isrc) VALUES (?,?,?)
            ON CONFLICT(track_id) DO UPDATE SET isrc=coalesce(monochrome_track_releases.isrc,excluded.isrc)
            WHERE monochrome_track_releases.release_id=excluded.release_id")
            .bind(id.to_string()).bind(release.to_string()).bind(projection::isrc(row))
            .execute(&self.db).await?;
        Ok(())
    }

    async fn release_result(
        &self,
        number: u64,
        pictures: bool,
        exact: Option<u64>,
    ) -> Result<DiscoveryResult, MetadataError> {
        let data = self.release_value(number, MONOCHROME).await?;
        let album = projection::release(&data, pictures).ok_or(MetadataError::InvalidResponse)?;
        let raw = projection::items(&data, "tracks");
        let mut tracks: Vec<_> = raw.iter().take(500).collect();
        tracks.sort_by_key(|row| projection::positions(row));
        let mut result = DiscoveryResult {
            albums: vec![album.clone()],
            partial: raw.len() > 500,
            ..Default::default()
        };
        for row in tracks {
            let Some(id) = projection::id(row, "trackId") else {
                continue;
            };
            if exact.is_some_and(|exact| id != exact)
                || projection::parent_id(row).is_some_and(|parent| parent != number)
            {
                continue;
            }
            if let Some(track) = projection::track(row, pictures, Some(&album)) {
                self.remember(id, number, row).await?;
                if projection::complete_credits(row) {
                    result
                        .complete_release_credits
                        .insert(track.id.clone(), projection::isrc(row));
                }
                result.tracks.push(track);
            }
        }
        Ok(result)
    }

    async fn search_tracks(
        &self,
        result: &mut DiscoveryResult,
        hits: &[Value],
        pictures: bool,
        use_listing: bool,
    ) -> Result<(), MetadataError> {
        let mut albums: BTreeMap<u64, Option<DiscoveryAlbum>> = if use_listing {
            result
                .albums
                .iter()
                .filter_map(|album| {
                    Some((
                        Entity::Album.monochrome_number(&album.id)?,
                        Some(album.clone()),
                    ))
                })
                .collect()
        } else {
            BTreeMap::new()
        };
        let mut extra = 0;
        for row in hits.iter().take(12) {
            let Some(id) = projection::id(row, "trackId") else {
                continue;
            };
            let album = if let Some(release) = projection::parent_id(row) {
                self.remember(id, release, row).await?;
                if extra < 2 {
                    if let std::collections::btree_map::Entry::Vacant(entry) = albums.entry(release)
                    {
                        extra += 1;
                        let info = self
                            .release_value(release, MONOCHROME)
                            .await
                            .ok()
                            .and_then(|info| projection::release(&info, pictures));
                        entry.insert(info);
                    }
                }
                albums.get(&release).and_then(Option::as_ref)
            } else {
                None
            };
            if let Some(track) = projection::track(row, pictures, album) {
                result.tracks.push(track)
            }
        }
        Ok(())
    }

    pub(crate) async fn import_artist_page(
        &self,
        id: &str,
    ) -> Result<DiscoveryResult, MetadataError> {
        let id = Entity::Artist
            .monochrome_number(id)
            .ok_or(MetadataError::Invalid)?;
        let pictures = MONOCHROME_ARTWORK.permitted(&self.db).await;
        self.artist_page(id, pictures, true).await
    }

    async fn artist_page(
        &self,
        id: u64,
        pictures: bool,
        exhaustive: bool,
    ) -> Result<DiscoveryResult, MetadataError> {
        let row = self.artist_value(id).await?;
        let artist = projection::artist(&row, pictures).ok_or(MetadataError::InvalidResponse)?;
        let mut found = DiscoveryResult {
            artists: vec![artist.clone()],
            ..Default::default()
        };
        let mut seen = HashSet::new();
        let releases: Vec<_> = ["albums", "releases", "singles", "compilations"]
            .into_iter()
            .flat_map(|k| projection::items(&row, k))
            .filter_map(|item| projection::release_for_artist(item, pictures, &artist))
            .filter(|album| seen.insert(album.id.clone()))
            .collect();
        let limit = if exhaustive { 1000 } else { 200 };
        found.partial = exhaustive && releases.len() > limit;
        found.albums = releases.into_iter().take(limit).collect();
        self.search_tracks(
            &mut found,
            projection::items(&row, "topTracks"),
            pictures,
            exhaustive,
        )
        .await?;
        Ok(found)
    }

    pub(crate) async fn discover(
        &self,
        query: &DiscoveryQuery,
    ) -> Result<DiscoveryResult, MetadataError> {
        if !MONOCHROME.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        let pictures = MONOCHROME_ARTWORK.permitted(&self.db).await;
        if query.offset != 0 {
            return Ok(DiscoveryResult::default());
        }
        if let Some(id) = &query.id {
            if query.q.is_some() {
                return Err(MetadataError::Invalid);
            }
            return match query.scope {
                Scope::Release => {
                    let id = Entity::Album
                        .monochrome_number(id)
                        .ok_or(MetadataError::Invalid)?;
                    self.release_result(id, pictures, None).await
                }
                Scope::Recording | Scope::RecordingAliases => {
                    let id = Entity::Track
                        .monochrome_number(id)
                        .ok_or(MetadataError::Invalid)?;
                    let release = self
                        .track_release(id)
                        .await?
                        .ok_or(MetadataError::Unavailable)?;
                    self.release_result(release, pictures, Some(id)).await
                }
                Scope::Artist => {
                    let id = Entity::Artist
                        .monochrome_number(id)
                        .ok_or(MetadataError::Invalid)?;
                    self.artist_page(id, pictures, false).await
                }
                _ => Err(MetadataError::Invalid),
            };
        }
        let text = query.q.as_deref().ok_or(MetadataError::Invalid)?;
        super::phrase(text)?;
        let mut found = DiscoveryResult::default();
        let (artists, releases, tracks) = tokio::join!(
            self.search_if(
                matches!(query.scope, Scope::All | Scope::Artist),
                Route::Artists(text)
            ),
            self.search_if(
                matches!(query.scope, Scope::All | Scope::Release),
                Route::Releases(text)
            ),
            self.search_if(
                matches!(query.scope, Scope::All | Scope::Recording),
                Route::Tracks(text)
            ),
        );
        let failed = artists.as_ref().is_some_and(Result::is_err)
            || releases.as_ref().is_some_and(Result::is_err)
            || tracks.as_ref().is_some_and(Result::is_err);
        let successful = artists.as_ref().is_some_and(Result::is_ok)
            || releases.as_ref().is_some_and(Result::is_ok)
            || tracks.as_ref().is_some_and(Result::is_ok);
        if failed && !successful {
            return Err(tracks
                .or(artists)
                .or(releases)
                .and_then(Result::err)
                .unwrap_or(MetadataError::Unavailable));
        }
        found.partial = failed;
        if let Some(Ok(data)) = artists {
            found.artists = projection::items(&data, "artists")
                .iter()
                .take(12)
                .filter_map(|v| projection::artist(v, pictures))
                .collect();
        }
        if let Some(Ok(data)) = releases {
            found.albums = projection::items(&data, "releases")
                .iter()
                .take(12)
                .filter_map(|v| projection::release(v, pictures))
                .collect();
        }
        if let Some(Ok(data)) = tracks {
            self.search_tracks(
                &mut found,
                projection::items(&data, "tracks"),
                pictures,
                false,
            )
            .await?;
        }
        Ok(found)
    }

    async fn search_if(
        &self,
        enabled: bool,
        route: Route<'_>,
    ) -> Option<Result<Value, MetadataError>> {
        if !enabled {
            return None;
        }
        let shape = match route {
            Route::Artists(_) => "artists",
            Route::Releases(_) => "releases",
            Route::Tracks(_) => "tracks",
            _ => return Some(Err(MetadataError::Invalid)),
        };
        Some(self.request(route, MONOCHROME).await.and_then(|data| {
            data[shape]
                .is_array()
                .then_some(data)
                .ok_or(MetadataError::InvalidResponse)
        }))
    }
}
