use std::{io::Cursor, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::{redirect::Policy, Client};
use sha2::{Digest, Sha256};
use tokio::{sync::Mutex, time::Instant};
use uuid::Uuid;

use super::Catalog;
use crate::auth::{local_peer, require_active, AuthFailure};

mod artist_group;
mod bandcamp;
pub(super) mod candidates;
pub(super) mod discovery;
mod manual;
mod netease;
use super::artwork_override::Kind;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_THUMBNAIL: usize = 256 * 1024;

pub(super) struct ArtworkService {
    http: Client,
    next: Mutex<Instant>,
}

struct Image {
    digest: String,
    bytes: Vec<u8>,
}

fn trusted_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host == "coverartarchive.org" || host == "archive.org" || host.ends_with(".archive.org")
        })
}

impl ArtworkService {
    pub(super) fn new(contact: &str) -> Result<Self, AuthFailure> {
        let http = Client::builder()
            .user_agent(format!(
                "MeowWave/{} ({})",
                env!("CARGO_PKG_VERSION"),
                contact.trim()
            ))
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(6))
            .redirect(Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && trusted_redirect(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .map_err(|_| AuthFailure::Unavailable)?;
        Ok(Self {
            http,
            next: Mutex::new(Instant::now()),
        })
    }

    async fn fetch(
        &self,
        kind: &'static str,
        mbid: Uuid,
        next: &mut Instant,
        database: &sqlx::SqlitePool,
    ) -> Result<Option<Image>, AuthFailure> {
        if *next > Instant::now() + Duration::from_secs(2) {
            return Err(AuthFailure::RateLimited(60));
        }
        tokio::time::sleep_until(*next).await;
        if !crate::metadata::source::CAA.permitted(database).await {
            return Ok(None);
        }
        *next = Instant::now() + Duration::from_secs(1);
        let mut response = self
            .http
            .get(format!(
                "https://coverartarchive.org/{kind}/{mbid}/front-250"
            ))
            .send()
            .await
            .map_err(|_| AuthFailure::Unavailable)?;
        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                let seconds = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(60)
                    .clamp(1, 86_400);
                *next = Instant::now() + Duration::from_secs(seconds);
                return Err(AuthFailure::RateLimited(seconds));
            }
            StatusCode::OK => {}
            _ => return Err(AuthFailure::Unavailable),
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_RESPONSE as u64)
        {
            return Err(AuthFailure::Unavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| AuthFailure::Unavailable)?
        {
            if chunk.len() > MAX_RESPONSE.saturating_sub(bytes.len()) {
                return Err(AuthFailure::Unavailable);
            }
            bytes.extend_from_slice(&chunk);
        }
        let image = tokio::task::spawn_blocking(move || thumbnail(bytes))
            .await
            .map_err(|_| AuthFailure::Unavailable)??;
        Ok(Some(image))
    }
}

fn thumbnail(bytes: Vec<u8>) -> Result<Image, AuthFailure> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| AuthFailure::Unavailable)?;
    if !matches!(
        reader.format(),
        Some(ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP)
    ) {
        return Err(AuthFailure::Unavailable);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| AuthFailure::Unavailable)?;
    let mut encoded = Cursor::new(Vec::new());
    decoded
        .thumbnail(256, 256)
        .write_to(&mut encoded, ImageFormat::WebP)
        .map_err(|_| AuthFailure::Unavailable)?;
    let bytes = encoded.into_inner();
    if bytes.is_empty() || bytes.len() > MAX_THUMBNAIL {
        return Err(AuthFailure::Unavailable);
    }
    Ok(Image {
        digest: digest_hex(&bytes),
        bytes,
    })
}

fn digest_hex(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        result.push(char::from(HEX[usize::from(byte >> 4)]));
        result.push(char::from(HEX[usize::from(byte & 15)]));
    }
    result
}

fn response(image: Option<Image>, headers: &HeaderMap) -> Response {
    let Some(image) = image else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let etag = format!("\"{}\"", image.digest);
    if headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        == Some(etag.as_str())
    {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, "private, max-age=3600".into()),
            ],
        )
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "image/webp".to_owned()),
            (header::ETAG, etag),
            (header::CACHE_CONTROL, "private, max-age=3600".into()),
        ],
        image.bytes,
    )
        .into_response()
}

pub(super) async fn get_artwork(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(release) = path.map_err(|_| AuthFailure::Validation)?;
    let account = authorize(&catalog, peer, &headers).await?;
    serve_artwork(&catalog, &headers, release, &account).await
}

pub(super) async fn album_card(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    use meowwave_native_music::{
        bandcamp_artwork, discovery_id::Entity, khinsider, monochrome_artwork, netease_artwork,
    };
    let Path((artist, album)) = path.map_err(|_| AuthFailure::Validation)?;
    if !Entity::Album.valid(&album) {
        return Err(AuthFailure::Validation);
    }
    let account = authorize(&catalog, peer, &headers).await?;
    let raw =
        super::metadata_api::discovery::artist_page_cache::album_cover(&catalog, artist, &album)
            .await
            .map_err(|_| AuthFailure::Unavailable)?;
    let url = raw.as_deref().and_then(|raw| {
        discovery::trusted_cover_url(raw)
            .or_else(|| netease_artwork::cover_url(raw))
            .or_else(|| bandcamp_artwork::cover_url(raw))
            .or_else(|| monochrome_artwork::cover_url(raw))
            .or_else(|| reqwest::Url::parse(raw).ok().filter(khinsider::artwork_url))
    });
    let Some(url) = url else {
        return Ok(response(None, &headers));
    };
    let image = discovery::fetch_bound_cover(&catalog, url, &account).await?;
    Ok(response(image, &headers))
}

pub(super) async fn linked_target(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(Kind, String)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    use crate::metadata::identity::{Entity, ExternalKey};
    let Path((kind, discovery_id)) = path.map_err(|_| AuthFailure::Validation)?;
    let (entity, query) = match kind {
        Kind::Artist => (
            Entity::Artist,
            "SELECT artist_id FROM discovery_artist_identities WHERE discovery_id=?",
        ),
        Kind::Recording => return Err(AuthFailure::Validation),
        Kind::Release => (
            Entity::Release,
            "SELECT release_id FROM discovery_album_identities WHERE discovery_id=?",
        ),
    };
    let key = ExternalKey::deezer(entity, &discovery_id).ok_or(AuthFailure::Validation)?;
    authorize(&catalog, peer, &headers).await?;
    let id: Option<String> = sqlx::query_scalar(query)
        .bind(key.id())
        .fetch_optional(&catalog.database)
        .await?;
    Ok(crate::operations::respond(
        StatusCode::OK,
        Some(serde_json::json!({"id":id})),
    ))
}

pub(super) async fn artist_artwork(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(artist) = path.map_err(|_| AuthFailure::Validation)?;
    let account = authorize(&catalog, peer, &headers).await?;
    let artist = {
        let mut db = catalog.database.acquire().await?;
        super::artist_identity_groups::canonical(&mut db, &artist.to_string())
            .await?
            .and_then(|id| Uuid::parse_str(&id).ok())
            .unwrap_or(artist)
    };
    let current = manual::current(&catalog, Kind::Artist, artist).await?;
    if current
        .selection
        .as_ref()
        .is_some_and(|selected| selected.choice == super::artwork_override::Choice::Upload)
    {
        return Ok(response(None, &headers));
    }
    let image = match manual::fetch(&catalog, &current, &account).await {
        Ok(Some(image)) => Some(image),
        Err(error) if current.locked => return Err(error),
        _ if current.locked => None,
        _ => match artist_group::public(&catalog, artist, &account).await? {
            Some(image) => Some(image),
            None => bandcamp::artist(&catalog, artist, &account).await?,
        },
    };
    Ok(response(image, &headers))
}

pub(super) async fn release_override_artwork(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(release) = path.map_err(|_| AuthFailure::Validation)?;
    let account = authorize(&catalog, peer, &headers).await?;
    let current = manual::current(&catalog, Kind::Release, release).await?;
    Ok(response(
        manual::fetch(&catalog, &current, &account).await?,
        &headers,
    ))
}

pub(super) async fn preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(Kind, Uuid, String)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    use super::artwork_override::{available, Current, Target};
    use meowwave_native_music::provider_registry::central::SourceSurface;

    local_peer(peer)?;
    let Path((kind, id, choice)) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = catalog.database.begin().await?;
    let (account, _) = crate::auth::require_admin(&mut *tx, &headers).await?;
    let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Server).await?;
    if choice == "automatic" {
        if kind != Kind::Artist {
            return Err(AuthFailure::Validation);
        }
        super::artwork_override::check_target(&mut tx, Target { kind, id }).await?;
        tx.commit().await?;
        let image = match artist_group::public(&catalog, id, &account).await? {
            Some(image) => Some(image),
            None => bandcamp::artist(&catalog, id, &account).await?,
        };
        return Ok(response(image, &headers));
    }
    let choice =
        super::artwork_override::Choice::read(&choice).map_err(|_| AuthFailure::Validation)?;
    let selection = available(&mut tx, Target { kind, id }, &policy)
        .await?
        .into_iter()
        .find_map(|(_, candidate)| (candidate.choice == choice).then_some(candidate))
        .ok_or(AuthFailure::Validation)?;
    tx.commit().await?;
    let current = Current {
        selection: Some(selection),
        ..Current::default()
    };
    Ok(response(
        manual::fetch(&catalog, &current, &account).await?,
        &headers,
    ))
}

pub(super) async fn recording_artwork(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let account = authorize(&catalog, peer, &headers).await?;
    let current = manual::current(&catalog, Kind::Recording, recording).await?;
    if let Some(image) = manual::fetch(&catalog, &current, &account).await? {
        return Ok(response(Some(image), &headers));
    }
    if current.locked {
        return Ok(response(None, &headers));
    }
    let release: Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
            JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT rel.id FROM release_tracks rt JOIN releases rel ON rel.id=rt.release_id
         JOIN release_groups g ON g.id=rel.group_id
         WHERE rt.recording_id IN (SELECT id FROM chain)
         ORDER BY CASE g.type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
            rel.release_date IS NULL, rel.release_date, rel.id LIMIT 1",
    )
    .bind(recording.to_string())
    .fetch_optional(&catalog.database)
    .await?;
    let mut upstream_error = None;
    if let Some(id) = release.and_then(|id| Uuid::parse_str(&id).ok()) {
        match serve_artwork(&catalog, &headers, id, &account).await {
            Ok(result) if result.status() != StatusCode::NO_CONTENT => return Ok(result),
            Ok(_) => {}
            Err(error) => upstream_error = Some(error),
        }
    }
    let known: Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
           JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT json_extract(m.metadata,'$.artwork_url') FROM catalog_track_metadata m
         JOIN recordings r ON r.id=m.recording_id
         WHERE r.id IN (SELECT id FROM chain) AND r.merged_to IS NULL",
    )
    .bind(recording.to_string())
    .fetch_optional(&catalog.database)
    .await?
    .flatten();
    if let Some(url) = known {
        match discovery::known_cover(&catalog, &headers, &url, &account).await {
            Ok(result) if result.status() != StatusCode::NO_CONTENT => return Ok(result),
            Ok(_) => {}
            Err(error) => upstream_error = Some(error),
        }
    }
    match netease::recording_cover(&catalog, recording, &account).await {
        Ok(Some(image)) => return Ok(response(Some(image), &headers)),
        Ok(None) => {}
        Err(error) => upstream_error = Some(error),
    }
    match bandcamp::recording(&catalog, recording, &account).await {
        Ok(Some(image)) => return Ok(response(Some(image), &headers)),
        Ok(None) => {}
        Err(error) => upstream_error = Some(error),
    }
    let result = discovery::recording_cover(&catalog, &headers, recording, &account).await?;
    if result.status() == StatusCode::NO_CONTENT {
        if let Some(error) = upstream_error {
            return Err(error);
        }
    }
    Ok(result)
}

async fn authorize(
    catalog: &Catalog,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> Result<String, AuthFailure> {
    local_peer(peer)?;
    let mut tx = catalog.database.begin().await?;
    let account = require_active(&mut *tx, headers).await?;
    tx.commit().await?;
    Ok(account.user_id)
}

async fn serve_artwork(
    catalog: &Catalog,
    headers: &HeaderMap,
    id: Uuid,
    account: &str,
) -> Result<Response, AuthFailure> {
    let current = manual::current(catalog, Kind::Release, id).await?;
    match manual::fetch(catalog, &current, account).await {
        Ok(Some(image)) => return Ok(response(Some(image), headers)),
        Err(error) if current.locked => return Err(error),
        _ if current.locked => return Ok(response(None, headers)),
        _ => {}
    }
    let evidence = candidates::ReleaseEvidence::load(&catalog.database, &id.to_string()).await?;
    let Some(policy) = crate::source_policy::server_rules(&catalog.database).await else {
        return Ok(response(None, headers));
    };
    let ordered = evidence.ordered(&policy);
    let image = tokio::time::timeout(
        Duration::from_secs(15),
        candidates::first_available(&ordered, |candidate| candidate.fetch(catalog, account)),
    )
    .await
    .map_err(|_| AuthFailure::Unavailable)??;
    Ok(response(image, headers))
}

#[cfg(test)]
mod tests;
