use std::{
    io::{Cursor, Read, Write},
    net::SocketAddr,
    path::{Path as FsPath, PathBuf},
    sync::Arc,
    time::Duration,
};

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
use crate::auth::{local_peer, now_ms, require_active, AuthFailure};

mod discovery;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const MAX_THUMBNAIL: usize = 256 * 1024;
const QUOTA: i64 = 512 * 1024 * 1024;
const DAY: i64 = 86_400_000;

pub(super) struct ArtworkService {
    root: PathBuf,
    http: Client,
    next: Mutex<Instant>,
}

struct Image {
    digest: String,
    bytes: Vec<u8>,
}

type Cached = (Option<String>, i64, i64);
type Source = (Option<String>, Option<String>);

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
    pub(super) fn new(root: PathBuf, contact: &str) -> Result<Self, AuthFailure> {
        let http = Client::builder()
            .user_agent(format!(
                "MeowWave/{} ({})",
                env!("CARGO_PKG_VERSION"),
                contact.trim()
            ))
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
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
            root,
            http,
            next: Mutex::new(Instant::now()),
        })
    }

    async fn fetch(
        &self,
        kind: &'static str,
        mbid: Uuid,
        next: &mut Instant,
    ) -> Result<Option<Image>, AuthFailure> {
        if *next > Instant::now() + Duration::from_secs(2) {
            return Err(AuthFailure::RateLimited(60));
        }
        tokio::time::sleep_until(*next).await;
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

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn read_image(root: &FsPath, digest: &str) -> Option<Image> {
    if !valid_digest(digest) {
        return None;
    }
    let path = root.join(format!("{digest}.webp"));
    let metadata = std::fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_THUMBNAIL as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_THUMBNAIL as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_THUMBNAIL || digest_hex(&bytes) != digest {
        return None;
    }
    Some(Image {
        digest: digest.to_owned(),
        bytes,
    })
}

fn write_image(root: &FsPath, image: &Image) -> Result<(), AuthFailure> {
    if read_image(root, &image.digest).is_some() {
        return Ok(());
    }
    std::fs::create_dir_all(root).map_err(|_| AuthFailure::Unavailable)?;
    let mut file = tempfile::NamedTempFile::new_in(root).map_err(|_| AuthFailure::Unavailable)?;
    file.write_all(&image.bytes)
        .map_err(|_| AuthFailure::Unavailable)?;
    file.as_file()
        .sync_all()
        .map_err(|_| AuthFailure::Unavailable)?;
    file.persist(root.join(format!("{}.webp", image.digest)))
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok(())
}

async fn cached(
    catalog: &Catalog,
    service: &ArtworkService,
    release: &str,
) -> Result<(Option<Image>, bool), AuthFailure> {
    let row: Option<Cached> = sqlx::query_as(
        "SELECT digest, observed_at, expires_at FROM artwork_cache WHERE release_id=?",
    )
    .bind(release)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((digest, observed, expires)) = row else {
        return Ok((None, false));
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if observed > now || observed < now.saturating_sub(30 * DAY) {
        return Ok((None, false));
    }
    let Some(digest) = digest else {
        return Ok((None, expires >= now));
    };
    let root = service.root.clone();
    let image = tokio::task::spawn_blocking(move || read_image(&root, &digest))
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let fresh = image.is_some() && expires >= now;
    Ok((image, fresh))
}

async fn source(catalog: &Catalog, id: &str) -> Result<Source, AuthFailure> {
    sqlx::query_as("SELECT
        (SELECT external_id FROM catalog_external_ids WHERE release_id=r.id AND provider='musicbrainz'),
        (SELECT external_id FROM catalog_external_ids WHERE release_group_id=r.group_id AND provider='musicbrainz')
        FROM releases r WHERE r.id=?")
        .bind(id).fetch_optional(&catalog.database).await?.ok_or(AuthFailure::ReleaseNotFound)
}

async fn store(
    catalog: &Catalog,
    service: &ArtworkService,
    id: &str,
    image: Option<(&Image, &'static str, Uuid)>,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if let Some((image, kind, mbid)) = image {
        let size = i64::try_from(image.bytes.len()).map_err(|_| AuthFailure::Unavailable)?;
        let additional: i64 = sqlx::query_scalar(
            "SELECT CASE WHEN EXISTS(SELECT 1 FROM artwork_blobs WHERE digest=?) THEN 0 ELSE ? END",
        )
        .bind(&image.digest)
        .bind(size)
        .fetch_one(&catalog.database)
        .await?;
        let total: i64 =
            sqlx::query_scalar("SELECT coalesce(sum(size_bytes),0) FROM artwork_blobs")
                .fetch_one(&catalog.database)
                .await?;
        if total.saturating_add(additional) > QUOTA {
            return Err(AuthFailure::Unavailable);
        }
        let root = service.root.clone();
        let copy = Image {
            digest: image.digest.clone(),
            bytes: image.bytes.clone(),
        };
        tokio::task::spawn_blocking(move || write_image(&root, &copy))
            .await
            .map_err(|_| AuthFailure::Unavailable)??;
        let mut tx = catalog.database.begin().await?;
        sqlx::query("INSERT OR IGNORE INTO artwork_blobs VALUES (?,?)")
            .bind(&image.digest)
            .bind(size)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO artwork_cache VALUES (?,?,?,?,?,?)
            ON CONFLICT(release_id) DO UPDATE SET digest=excluded.digest,source_kind=excluded.source_kind,
            source_mbid=excluded.source_mbid,observed_at=excluded.observed_at,expires_at=excluded.expires_at")
            .bind(id).bind(&image.digest).bind(kind).bind(mbid.to_string()).bind(now).bind(now.saturating_add(7*DAY))
            .execute(&mut *tx).await?;
        // Never replace a manually set cover reference.
        let changed = sqlx::query("UPDATE releases SET cover_ref=?, revision=revision+1 WHERE id=? AND cover_ref IS NULL
            AND NOT EXISTS (SELECT 1 FROM metadata_evidence WHERE kind='release' AND entity_id=? AND field='cover_ref' AND locked_by IS NOT NULL)")
            .bind(format!("/v1/catalog/releases/{id}/artwork")).bind(id).bind(id).execute(&mut *tx).await?.rows_affected();
        if changed != 0 {
            super::release_sync::publish(&mut tx, id, now).await?;
        }
        tx.commit().await?;
    } else {
        sqlx::query(
            "INSERT INTO artwork_cache VALUES (?,NULL,NULL,NULL,?,?)
            ON CONFLICT(release_id) DO UPDATE SET digest=NULL,source_kind=NULL,source_mbid=NULL,
            observed_at=excluded.observed_at,expires_at=excluded.expires_at",
        )
        .bind(id)
        .bind(now)
        .bind(now.saturating_add(DAY))
        .execute(&catalog.database)
        .await?;
    }
    Ok(())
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
    serve_artwork(&catalog, &headers, &release.to_string(), &account).await
}

pub(super) async fn recording_artwork(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let account = authorize(&catalog, peer, &headers).await?;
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
    if let Some(id) = release {
        let result = serve_artwork(&catalog, &headers, &id, &account).await?;
        if result.status() != StatusCode::NO_CONTENT {
            return Ok(result);
        }
    }
    discovery::recording_cover(&catalog, &headers, recording, &account).await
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
    id: &str,
    account: &str,
) -> Result<Response, AuthFailure> {
    let (release_mbid, group_mbid) = source(catalog, id).await?;
    if release_mbid.is_none() && group_mbid.is_none() {
        return Ok(response(None, headers));
    }
    let service = catalog.artwork.as_ref().ok_or(AuthFailure::Unavailable)?;
    let (old, fresh) = cached(catalog, service, id).await?;
    if fresh {
        return Ok(response(old, headers));
    }
    catalog
        .metadata_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.to_owned(), 10, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    // One upstream image operation at a time; callers can keep a placeholder.
    let mut next = service
        .next
        .try_lock()
        .map_err(|_| AuthFailure::RateLimited(1))?;
    let (old_after_lock, fresh) = cached(catalog, service, id).await?;
    if fresh {
        return Ok(response(old_after_lock, headers));
    }
    let old = old_after_lock.or(old);
    for (kind, mbid) in [("release", release_mbid), ("release-group", group_mbid)] {
        let Some(mbid) = mbid.and_then(|value| Uuid::parse_str(&value).ok()) else {
            continue;
        };
        match service.fetch(kind, mbid, &mut next).await {
            Ok(Some(image)) => {
                store(catalog, service, id, Some((&image, kind, mbid))).await?;
                return Ok(response(Some(image), headers));
            }
            Ok(None) => {}
            Err(error) => return old.map(|image| response(Some(image), headers)).ok_or(error),
        }
    }
    store(catalog, service, id, None).await?;
    Ok(response(None, headers))
}

#[cfg(test)]
mod tests;
