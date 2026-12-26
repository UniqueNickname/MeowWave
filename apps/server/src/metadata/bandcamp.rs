//! Public Bandcamp metadata only. No cookies, account, audio requests or raw page cache.
mod artist_evidence;
mod parse;
#[cfg(test)]
mod tests;
use super::{
    backoff::RequestGate,
    deezer::{DiscoveryQuery, DiscoveryResult, Scope},
    single_flight::SingleFlight,
    source::{NetworkSource, BANDCAMP, BANDCAMP_ARTWORK},
    MetadataError,
};
use meowwave_native_music::discovery_id::Entity;
use reqwest::{Client, StatusCode, Url};
use sqlx::SqlitePool;
use std::{collections::HashMap, time::Duration};
use tokio::{
    sync::{Mutex, Semaphore},
    time::{sleep_until, Instant},
};

const SEARCH: &str = "https://bandcamp.com/api/bcsearch_public_api/1/autocomplete_elastic";
const LIMIT: usize = 3 * 1024 * 1024;

pub(crate) struct Bandcamp {
    db: SqlitePool,
    http: Client,
    gate: Mutex<RequestGate>,
    slots: Semaphore,
    flight: SingleFlight,
    cache: Mutex<HashMap<String, (Instant, DiscoveryResult)>>,
    #[cfg(test)]
    fixture: Option<Url>,
}

pub(crate) fn entity(scope: Scope) -> Option<Entity> {
    match scope {
        Scope::Recording | Scope::RecordingAliases => Some(Entity::Track),
        Scope::Artist => Some(Entity::Artist),
        Scope::Release => Some(Entity::Album),
        Scope::All => None,
    }
}

impl Bandcamp {
    pub(crate) fn new(db: SqlitePool) -> Result<Self, MetadataError> {
        let http = Client::builder()
            .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(12))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            db,
            http,
            gate: Mutex::new(RequestGate::for_provider("Bandcamp")),
            slots: Semaphore::new(6),
            flight: SingleFlight::default(),
            cache: Mutex::new(HashMap::new()),
            #[cfg(test)]
            fixture: None,
        })
    }

    async fn request(
        &self,
        url: &Url,
        search: Option<(&str, Scope)>,
        operation: NetworkSource,
    ) -> Result<Vec<u8>, MetadataError> {
        if (search.is_some() && url.as_str() != SEARCH)
            || (search.is_none() && parse::kind(url).is_none())
        {
            return Err(MetadataError::Invalid);
        }
        let _permit = self.slots.try_acquire().map_err(|_| MetadataError::Busy)?;
        {
            let mut gate = self.gate.lock().await;
            if gate.blocked() {
                return Err(MetadataError::RateLimited);
            }
            sleep_until(gate.next).await;
            gate.next = Instant::now() + Duration::from_millis(500);
        }
        #[cfg(test)]
        let url = &self
            .fixture
            .as_ref()
            .map(|base| base.join(url.path()).unwrap())
            .unwrap_or_else(|| url.clone());
        let request = if let Some((query, scope)) = search {
            let filter = match scope {
                Scope::Artist => "b",
                Scope::Release => "a",
                Scope::Recording => "t",
                _ => "",
            };
            self.http.post(url.clone()).json(&serde_json::json!({
                "search_text": query,
                "search_filter": filter,
                "full_page": false,
                "fan_id": null,
            }))
        } else {
            self.http.get(url.clone())
        };
        if !operation.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        if super::debug_enabled() {
            let stage = if search.is_some() {
                "autocomplete"
            } else {
                "page"
            };
            eprintln!("Metadata discovery: source=bandcamp stage={stage}");
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| MetadataError::Unavailable)?;
        if response.status() == StatusCode::TOO_MANY_REQUESTS || response.status().is_server_error()
        {
            let delay = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .map(|n| n.min(3600));
            self.gate
                .lock()
                .await
                .failure("metadata temporarily unavailable", delay);
            return Err(MetadataError::RateLimited);
        }
        if response.status() != StatusCode::OK {
            return Err(MetadataError::Unavailable);
        }
        if response.content_length().is_some_and(|n| n > LIMIT as u64) {
            return Err(MetadataError::InvalidResponse);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| MetadataError::Unavailable)?
        {
            if bytes.len() + chunk.len() > LIMIT {
                return Err(MetadataError::InvalidResponse);
            }
            bytes.extend_from_slice(&chunk);
        }
        let mut gate = self.gate.lock().await;
        if !gate.blocked() {
            gate.success()
        }
        Ok(bytes)
    }

    async fn page(&self, url: &Url, id: Option<&str>) -> Result<parse::Page, MetadataError> {
        parse::detail(&self.request(url, None, BANDCAMP).await?, url, id)
    }

    pub(crate) async fn exact_cover(&self, kind: Entity, id: &str) -> Option<Url> {
        kind.bandcamp_number(id)?;
        if !BANDCAMP_ARTWORK.permitted(&self.db).await {
            return None;
        }
        let location: String =
            sqlx::query_scalar("SELECT page FROM bandcamp_metadata_pages WHERE discovery_id=?")
                .bind(id)
                .fetch_optional(&self.db)
                .await
                .ok()??;
        let url = Url::parse(&location).ok()?;
        if parse::kind(&url) != Some(kind) {
            return None;
        }
        let bytes = self.request(&url, None, BANDCAMP_ARTWORK).await.ok()?;
        parse::detail(&bytes, &url, Some(id)).ok()?.cover
    }

    async fn fetch(
        self: &std::sync::Arc<Self>,
        q: &DiscoveryQuery,
        deadline: Instant,
    ) -> Result<parse::Page, MetadataError> {
        if let Some(id) = &q.id {
            let location: Option<String> =
                sqlx::query_scalar("SELECT page FROM bandcamp_metadata_pages WHERE discovery_id=?")
                    .bind(id)
                    .fetch_optional(&self.db)
                    .await?;
            let Some(location) = location else {
                return Ok(parse::Page::default());
            };
            let url = Url::parse(&location).map_err(|_| MetadataError::InvalidResponse)?;
            if parse::kind(&url) != entity(q.scope) {
                return Err(MetadataError::InvalidResponse);
            }
            return self.page(&url, Some(id)).await;
        }
        let text = q.q.as_deref().ok_or(MetadataError::Invalid)?.trim();
        if let Ok(url) = Url::parse(text) {
            let category = parse::kind(&url).ok_or(MetadataError::Invalid)?;
            if entity(q.scope).is_some_and(|e| e != category) {
                return Err(MetadataError::Invalid);
            }
            return self.page(&url, None).await;
        }
        let url = Url::parse(SEARCH).map_err(|_| MetadataError::Invalid)?;
        let mut page = parse::hints(
            &self.request(&url, Some((text, q.scope)), BANDCAMP).await?,
            q.scope,
            text,
        )?;
        // Autocomplete omits duration. Verify the ID on the public page before exposing a track.
        let mut tasks = tokio::task::JoinSet::new();
        for (index, (id, url)) in page.tracks.drain(..).take(3).enumerate() {
            let this = self.clone();
            tasks.spawn(async move { (index, this.page(&url, Some(&id)).await) });
        }
        let mut tracks = Vec::new();
        // One slow detail page must not discard verified results from the same search.
        while !tasks.is_empty() {
            let Ok(Some(outcome)) = tokio::time::timeout_at(deadline, tasks.join_next()).await
            else {
                page.result.partial = true;
                break;
            };
            match outcome {
                Ok((i, Ok(detail))) => {
                    page.locators.extend(detail.locators);
                    tracks.push((i, detail.result.tracks));
                }
                _ => page.result.partial = true,
            }
        }
        tracks.sort_by_key(|(index, _)| *index);
        page.result.tracks = tracks.into_iter().flat_map(|(_, tracks)| tracks).collect();
        Ok(page)
    }

    pub(crate) async fn discover(
        self: &std::sync::Arc<Self>,
        query: &DiscoveryQuery,
    ) -> Result<DiscoveryResult, MetadataError> {
        self.discover_with_budget(query, Duration::from_secs(18))
            .await
    }

    pub(crate) async fn discover_with_budget(
        self: &std::sync::Arc<Self>,
        query: &DiscoveryQuery,
        budget: Duration,
    ) -> Result<DiscoveryResult, MetadataError> {
        let deadline = Instant::now() + budget;
        // Leave time to persist verified page locators even when a detail request stalls.
        // A fixed 250 ms can be exhausted by SQLite scheduling under load.
        let persistence_reserve = (budget / 4).min(Duration::from_secs(1));
        let mut result =
            tokio::time::timeout_at(deadline, self.lookup(query, deadline - persistence_reserve))
                .await
                .unwrap_or(Err(MetadataError::Unavailable))?;
        if !BANDCAMP_ARTWORK.permitted(&self.db).await {
            for artist in &mut result.artists {
                artist.artwork = None;
            }
            for album in &mut result.albums {
                hide_album_artwork(album);
            }
            for track in &mut result.tracks {
                track.artist.artwork = None;
                if let Some(album) = &mut track.album {
                    hide_album_artwork(album);
                }
            }
        }
        Ok(result)
    }

    async fn lookup(
        self: &std::sync::Arc<Self>,
        query: &DiscoveryQuery,
        deadline: Instant,
    ) -> Result<DiscoveryResult, MetadataError> {
        if !BANDCAMP.permitted(&self.db).await {
            return Err(MetadataError::Unavailable);
        }
        if query.offset != 0 {
            return Ok(DiscoveryResult::default());
        }
        let key = serde_json::to_string(query).map_err(|_| MetadataError::Invalid)?;
        let _flight = self.flight.enter(&key).await?;
        {
            let mut cache = self.cache.lock().await;
            cache.retain(|_, (expires, _)| *expires > Instant::now());
            if let Some((_, value)) = cache.get(&key) {
                return Ok(value.clone());
            }
        }
        let page = self.fetch(query, deadline).await?;
        if !page.locators.is_empty() {
            let mut tx = self.db.begin().await?;
            for (id, url) in page.locators {
                sqlx::query("INSERT INTO bandcamp_metadata_pages(discovery_id,page) VALUES (?,?)
                    ON CONFLICT(discovery_id) DO UPDATE SET page=excluded.page WHERE page<>excluded.page")
                    .bind(id).bind(url).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        let result = page.result;
        if !result.partial {
            let ttl = if result.tracks.is_empty()
                && result.artists.is_empty()
                && result.albums.is_empty()
            {
                if query.id.is_some() {
                    return Ok(result);
                }
                30
            } else if query.id.is_some() && matches!(query.scope, Scope::Artist) {
                60
            } else {
                300
            };
            let mut cache = self.cache.lock().await;
            if cache.len() >= 128 {
                if let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, v)| v.0)
                    .map(|(k, _)| k.clone())
                {
                    cache.remove(&oldest);
                }
            }
            cache.insert(
                key,
                (Instant::now() + Duration::from_secs(ttl), result.clone()),
            );
        }
        Ok(result)
    }
}

fn hide_album_artwork(album: &mut super::deezer::DiscoveryAlbum) {
    album.artwork = None;
    if let Some(artist) = &mut album.artist {
        artist.artwork = None;
    }
}
