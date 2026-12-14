//! Shared MusicBrainz adapter. Create one instance per server, never per request.
use std::time::Duration;

use reqwest::{redirect::Policy, Client, StatusCode};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sqlx::SqlitePool;
use tokio::{
    sync::{Mutex, Semaphore},
    time::{sleep_until, Instant},
};
use uuid::Uuid;

pub mod aliases;
mod backoff;
pub mod deezer;
mod dto;
pub(crate) mod release_discovery;
pub mod resolver;
pub use dto::{
    Alias, Artist, ArtistCredit, Medium, Recording, RecordingPage, Release, ReleaseGroup,
    ReleaseSummary, ReleaseTrack,
};

const BASE: &str = "https://musicbrainz.org/ws/2";
const MAX_BODY: usize = 2 * 1024 * 1024;
const DAY: i64 = 86_400_000;
const POSITIVE_TTL: i64 = 7 * DAY;
const NEGATIVE_TTL: i64 = 3_600_000;
const MAX_STALE: i64 = 30 * DAY;

#[derive(Debug, thiserror::Error)]
pub enum MetadataError {
    #[error("invalid metadata request")]
    Invalid,
    #[error("metadata provider unavailable")]
    Unavailable,
    #[error("metadata response invalid")]
    InvalidResponse,
    #[error("metadata provider busy")]
    Busy,
    #[error("metadata provider rate limited")]
    RateLimited,
    #[error("metadata cache unavailable")]
    Cache(#[from] sqlx::Error),
}

#[derive(Debug, Clone, Serialize)]
pub struct MetadataResult<T> {
    pub data: Option<T>,
    pub stale: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryScope {
    All,
    Recording,
    Artist,
    Release,
}

pub struct MusicBrainz {
    database: SqlitePool,
    http: Client,
    base: String,
    gate: Mutex<backoff::RequestGate>,
    admission: Semaphore,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ArtistTags {
    pub(crate) id: Uuid,
    #[serde(default)]
    pub(crate) tags: Vec<Tag>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Tag {
    pub(crate) name: String,
    pub(crate) count: i64,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ArtistRecordings {
    pub(crate) recordings: Vec<Recording>,
}

impl MusicBrainz {
    /// Contact is supplied by the installation owner; no fabricated address.
    pub fn new(database: SqlitePool, contact: &str) -> Result<Self, MetadataError> {
        if contact.trim().is_empty() || contact.len() > 200 || contact.chars().any(char::is_control)
        {
            return Err(MetadataError::Invalid);
        }
        let http = Client::builder()
            .user_agent(format!(
                "MeowWave/{} ({})",
                env!("CARGO_PKG_VERSION"),
                contact.trim()
            ))
            .redirect(Policy::none())
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| MetadataError::Unavailable)?;
        Ok(Self {
            database,
            http,
            base: BASE.into(),
            gate: Mutex::new(backoff::RequestGate::new()),
            admission: Semaphore::new(8),
        })
    }

    pub(crate) fn ready_for_background(&self) -> bool {
        self.gate.try_lock().is_ok_and(|gate| !gate.blocked())
    }

    pub async fn search_recordings(
        &self,
        title: &str,
        artist: Option<&str>,
        offset: u16,
    ) -> Result<MetadataResult<RecordingPage>, MetadataError> {
        let query = recording_query(title, artist, offset)?;
        self.get(
            "recording",
            &[
                ("query", query),
                ("limit", "25".into()),
                ("offset", offset.to_string()),
            ],
        )
        .await
    }

    pub async fn discover(
        &self,
        query: &str,
        scope: DiscoveryScope,
        offset: u16,
    ) -> Result<MetadataResult<RecordingPage>, MetadataError> {
        let query = discovery_query(query, scope, offset)?;
        self.get(
            "recording",
            &[
                ("query", query),
                ("limit", "25".into()),
                ("offset", offset.to_string()),
            ],
        )
        .await
    }

    pub async fn recording(&self, id: Uuid) -> Result<MetadataResult<Recording>, MetadataError> {
        let result: MetadataResult<Recording> = self
            .get(
                &format!("recording/{id}"),
                &[("inc", "artist-credits+releases+isrcs".into())],
            )
            .await?;
        check_identity(result, id, |recording| recording.id)
    }

    pub async fn artist(&self, id: Uuid) -> Result<MetadataResult<Artist>, MetadataError> {
        let result: MetadataResult<Artist> = self
            .get(&format!("artist/{id}"), &[("inc", "aliases".into())])
            .await?;
        check_identity(result, id, |artist| artist.id)
    }

    pub(crate) async fn artist_tags(
        &self,
        id: Uuid,
    ) -> Result<MetadataResult<ArtistTags>, MetadataError> {
        let result = self
            .get(&format!("artist/{id}"), &[("inc", "tags".into())])
            .await?;
        check_identity(result, id, |artist: &ArtistTags| artist.id)
    }

    pub(crate) async fn artist_recordings(
        &self,
        id: Uuid,
    ) -> Result<MetadataResult<ArtistRecordings>, MetadataError> {
        self.get_with_ttl(
            "recording",
            &[
                ("artist", id.to_string()),
                ("inc", "artist-credits+isrcs".into()),
                ("limit", "25".into()),
            ],
            DAY,
        )
        .await
    }

    pub async fn release_group(
        &self,
        id: Uuid,
    ) -> Result<MetadataResult<ReleaseGroup>, MetadataError> {
        let result: MetadataResult<ReleaseGroup> = self
            .get(
                &format!("release-group/{id}"),
                &[("inc", "artist-credits+releases".into())],
            )
            .await?;
        check_identity(result, id, |group| group.id)
    }

    pub async fn release(&self, id: Uuid) -> Result<MetadataResult<Release>, MetadataError> {
        let result: MetadataResult<Release> = self
            .get(
                &format!("release/{id}"),
                &[(
                    "inc",
                    "artist-credits+recordings+release-groups+media".into(),
                )],
            )
            .await?;
        check_identity(result, id, |release| release.id)
    }

    async fn get<T: DeserializeOwned + Serialize>(
        &self,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<MetadataResult<T>, MetadataError> {
        self.get_with_ttl(path, params, POSITIVE_TTL).await
    }

    async fn get_with_ttl<T: DeserializeOwned + Serialize>(
        &self,
        path: &str,
        params: &[(&str, String)],
        positive_ttl: i64,
    ) -> Result<MetadataResult<T>, MetadataError> {
        let key = serde_json::to_string(&(path, params)).map_err(|_| MetadataError::Invalid)?;
        if let Some(entry) = self.cached(&key, false).await? {
            return Ok(entry);
        }
        // Serialize upstream traffic, coalesce identical misses via second cache check,
        // and cap waiting requests. No database transaction spans a network call.
        let _permit = self
            .admission
            .try_acquire()
            .map_err(|_| MetadataError::Busy)?;
        let mut gate = tokio::time::timeout(Duration::from_secs(20), self.gate.lock())
            .await
            .map_err(|_| MetadataError::Busy)?;
        if let Some(entry) = self.cached(&key, false).await? {
            return Ok(entry);
        }
        if gate.blocked() || gate.next > Instant::now() + Duration::from_secs(2) {
            return self
                .cached(&key, true)
                .await?
                .ok_or(MetadataError::RateLimited);
        }
        sleep_until(gate.next).await;
        gate.next = Instant::now() + Duration::from_secs(1);
        let response = self
            .http
            .get(format!("{}/{path}", self.base))
            .query(&[("fmt", "json")])
            .query(params)
            .send()
            .await;
        let result = match response {
            Ok(response) if response.status() == StatusCode::NOT_FOUND => Ok(None),
            Ok(response)
                if matches!(
                    response.status(),
                    StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
                ) =>
            {
                let delay = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(60)
                    .clamp(1, 86_400);
                gate.failure(&format!("HTTP {}", response.status()), Some(delay));
                Err(MetadataError::RateLimited)
            }
            Ok(response) if response.status().is_success() => {
                let result = read_json(response).await.map(Some);
                if let Err(error) = &result {
                    gate.failure(&error.to_string(), None);
                }
                result
            }
            Ok(response) => {
                gate.failure(&format!("upstream HTTP {}", response.status()), None);
                Err(MetadataError::Unavailable)
            }
            Err(error) => {
                gate.failure(transport_reason(&error), None);
                Err(MetadataError::Unavailable)
            }
        };
        match result {
            Ok(data) => {
                gate.success();
                let empty = data.as_ref().is_some_and(|value| {
                    serde_json::to_value(value).ok().and_then(|value| {
                        value
                            .get("recordings")
                            .and_then(|recordings| recordings.as_array())
                            .map(Vec::is_empty)
                    }) == Some(true)
                });
                let ttl = if data.is_none() || empty {
                    NEGATIVE_TTL
                } else {
                    positive_ttl
                };
                self.store(&key, &data, ttl).await?;
                Ok(MetadataResult { data, stale: false })
            }
            Err(error) => self.cached(&key, true).await?.ok_or(error),
        }
    }

    async fn cached<T: DeserializeOwned>(
        &self,
        key: &str,
        stale: bool,
    ) -> Result<Option<MetadataResult<T>>, MetadataError> {
        let now = crate::auth::now_ms().ok_or(MetadataError::Unavailable)?;
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT payload, expires_at FROM metadata_provider_cache
             WHERE provider = 'musicbrainz' AND cache_key = ? AND observed_at <= ? AND
             (expires_at >= ? OR (? AND observed_at >= ? AND payload <> 'null'))",
        )
        .bind(key)
        .bind(now)
        .bind(now)
        .bind(stale)
        .bind(now.saturating_sub(MAX_STALE))
        .fetch_optional(&self.database)
        .await?;
        row.map(|(payload, expiry)| {
            Ok(MetadataResult {
                data: serde_json::from_str(&payload).map_err(|_| MetadataError::InvalidResponse)?,
                stale: expiry < now,
            })
        })
        .transpose()
    }

    async fn store<T: Serialize>(
        &self,
        key: &str,
        data: &Option<T>,
        ttl: i64,
    ) -> Result<(), MetadataError> {
        let now = crate::auth::now_ms().ok_or(MetadataError::Unavailable)?;
        let payload = serde_json::to_string(data).map_err(|_| MetadataError::InvalidResponse)?;
        if payload.len() > MAX_BODY {
            return Err(MetadataError::InvalidResponse);
        }
        let mut transaction = self.database.begin().await?;
        sqlx::query("DELETE FROM metadata_provider_cache WHERE observed_at < ?")
            .bind(now.saturating_sub(MAX_STALE))
            .execute(&mut *transaction)
            .await?;
        sqlx::query(
            "INSERT INTO metadata_provider_cache VALUES ('musicbrainz', ?, ?, ?, ?)
             ON CONFLICT(provider, cache_key) DO UPDATE SET payload=excluded.payload,
             observed_at=excluded.observed_at, expires_at=excluded.expires_at",
        )
        .bind(key)
        .bind(payload)
        .bind(now)
        .bind(now.saturating_add(ttl))
        .execute(&mut *transaction)
        .await?;
        // Bound both row count and total bytes, including a large release response.
        sqlx::query("DELETE FROM metadata_provider_cache WHERE rowid IN (
             SELECT rowid FROM metadata_provider_cache ORDER BY observed_at DESC, rowid DESC LIMIT -1 OFFSET 1024)")
            .execute(&mut *transaction).await?;
        sqlx::query(
            "DELETE FROM metadata_provider_cache WHERE rowid IN (
             SELECT rowid FROM (SELECT rowid, sum(length(CAST(payload AS BLOB))) OVER
             (ORDER BY observed_at DESC, rowid DESC) AS total FROM metadata_provider_cache)
             WHERE total > 67108864)",
        )
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }
}

fn transport_reason(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection failed (DNS, TLS or network)"
    } else {
        "request failed"
    }
}

pub(crate) fn debug_enabled() -> bool {
    std::env::var("MEOWWAVE_METADATA_DEBUG")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "1" | "true" | "on"))
}

fn check_identity<T>(
    result: MetadataResult<T>,
    id: Uuid,
    key: impl Fn(&T) -> Uuid,
) -> Result<MetadataResult<T>, MetadataError> {
    if result.data.as_ref().is_some_and(|value| key(value) != id) {
        return Err(MetadataError::InvalidResponse);
    }
    Ok(result)
}

async fn read_json<T: DeserializeOwned>(
    mut response: reqwest::Response,
) -> Result<T, MetadataError> {
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BODY as u64)
    {
        return Err(MetadataError::InvalidResponse);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| MetadataError::Unavailable)?
    {
        if chunk.len() > MAX_BODY.saturating_sub(bytes.len()) {
            return Err(MetadataError::InvalidResponse);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| MetadataError::InvalidResponse)
}

fn phrase(value: &str) -> Result<String, MetadataError> {
    if value.trim().is_empty() || value.chars().count() > 200 || value.chars().any(char::is_control)
    {
        return Err(MetadataError::Invalid);
    }
    Ok(format!(
        "\"{}\"",
        value.trim().replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

fn discovery_query(
    query: &str,
    scope: DiscoveryScope,
    offset: u16,
) -> Result<String, MetadataError> {
    if offset > 500 || !offset.is_multiple_of(25) {
        return Err(MetadataError::Invalid);
    }
    let words = query
        .split_whitespace()
        .map(phrase)
        .collect::<Result<Vec<_>, _>>()?;
    let query = phrase(query)?;
    let combined = words
        .iter()
        .map(|word| format!("(recording:{word} OR artist:{word} OR release:{word})"))
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(match scope {
        DiscoveryScope::All => combined,
        DiscoveryScope::Recording => format!("recording:{query}"),
        DiscoveryScope::Artist => format!("artist:{query}"),
        DiscoveryScope::Release => format!("release:{query}"),
    })
}

fn recording_query(
    title: &str,
    artist: Option<&str>,
    offset: u16,
) -> Result<String, MetadataError> {
    if offset > 500 || !offset.is_multiple_of(25) {
        return Err(MetadataError::Invalid);
    }
    let mut query = format!("recording:{}", phrase(title)?);
    if let Some(artist) = artist {
        query.push_str(&format!(" AND artist:{}", phrase(artist)?));
    }
    Ok(query)
}

#[cfg(test)]
mod tests;
