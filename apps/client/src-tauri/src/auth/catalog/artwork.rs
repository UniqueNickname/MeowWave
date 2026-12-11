use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, StatusCode};
use serde::Deserialize;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};
use crate::auth::{
    endpoint,
    sync_snapshot::{open_database, profile_path},
};

pub(crate) mod discovery;
mod shared;

const LIMIT: usize = 262_144;
const TTL: i64 = 3_600_000;
const MAX_STALE: i64 = 30 * 86_400_000;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Recording,
    Release,
}

impl Kind {
    fn plural(&self) -> &'static str {
        match self {
            Self::Recording => "recordings",
            Self::Release => "releases",
        }
    }
}

#[derive(sqlx::FromRow)]
struct Cached {
    bytes: Vec<u8>,
    etag: Option<String>,
    expires_at: i64,
    observed_at: i64,
}

fn clock() -> Result<i64, AuthError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|value| i64::try_from(value.as_millis()).ok())
        .ok_or(AuthError::UnexpectedResponse)
}

fn valid(bytes: &[u8]) -> bool {
    (12..=LIMIT).contains(&bytes.len())
        && bytes.starts_with(b"RIFF")
        && &bytes[8..12] == b"WEBP"
        && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize == bytes.len() - 8
}

fn data_url(bytes: &[u8]) -> Option<String> {
    valid(bytes).then(|| format!("data:image/webp;base64,{}", STANDARD.encode(bytes)))
}

#[tauri::command]
pub(crate) async fn catalog_artwork(
    state: State<'_, AuthClient>,
    kind: Kind,
    id: Uuid,
    full_size: Option<bool>,
    images: State<'_, discovery::DiscoveryArtwork>,
) -> Result<Option<String>, AuthError> {
    if full_size == Some(true) && matches!(&kind, Kind::Release) {
        if let Some(image) = shared::get(&state, id).await? {
            return Ok(Some(image));
        }
    }
    if matches!(&kind, Kind::Recording) {
        if let Some(image) = super::display_metadata::artwork(&state, &images, id).await? {
            return Ok(Some(image));
        }
    }
    get(&state, kind, id, None).await
}

#[cfg(windows)]
pub(crate) async fn download_cover(
    state: &AuthClient,
    scope: &super::external::ProfileScope,
    kind: Kind,
    id: Uuid,
) -> Result<Option<String>, AuthError> {
    get(state, kind, id, Some(scope)).await
}

async fn get(
    state: &AuthClient,
    kind: Kind,
    id: Uuid,
    expected: Option<&super::external::ProfileScope>,
) -> Result<Option<String>, AuthError> {
    // Do not hold the session lock or a DB transaction across an optional image request.
    let (origin, user, device, access, path) = {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        (
            session.origin.clone(),
            session.user.id,
            session.device,
            session.access.clone(),
            profile_path(&state.data_root, &session.origin, session.user.id),
        )
    };
    if expected.is_some_and(|scope| scope.path != path || scope.device != device) {
        return Err(AuthError::AuthSessionExpired);
    }
    let key = format!("{}/{id}", kind.plural());
    let now = clock()?;
    let mut db = open_database(&path).await?;
    let cached: Option<Cached> = sqlx::query_as(
        "SELECT bytes,etag,expires_at,observed_at FROM local_artwork_cache WHERE cache_key=?",
    )
    .bind(&key)
    .fetch_optional(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    drop(db);
    let cached = cached.filter(|row| {
        row.observed_at <= now
            && row.observed_at >= now.saturating_sub(MAX_STALE)
            && valid(&row.bytes)
    });
    if let Some(row) = cached.as_ref().filter(|row| row.expires_at >= now) {
        let current = state.session.lock().await;
        if !current.as_ref().is_some_and(|s| {
            s.origin == origin && s.user.id == user && s.device == device && s.can_read_offline()
        }) {
            return Err(AuthError::AuthSessionExpired);
        }
        return Ok(data_url(&row.bytes));
    }
    let url = endpoint(&origin, &format!("v1/catalog/{key}/artwork"))?;
    let mut request = state
        .http
        .get(url)
        .bearer_auth(access.as_str())
        .timeout(Duration::from_secs(18));
    if let Some(etag) = cached.as_ref().and_then(|row| row.etag.as_ref()) {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    let outcome = fetch(request).await;
    let current = state.session.lock().await;
    if !current.as_ref().is_some_and(|s| {
        s.origin == origin && s.user.id == user && s.device == device && s.can_read_offline()
    }) {
        return Err(AuthError::AuthSessionExpired);
    }
    let (bytes, etag) = match outcome {
        Outcome::Unavailable => return Ok(cached.and_then(|row| data_url(&row.bytes))),
        Outcome::Denied => return Ok(None),
        Outcome::Missing => {
            let mut db = open_database(&path).await?;
            sqlx::query("DELETE FROM local_artwork_cache WHERE cache_key=?")
                .bind(key)
                .execute(&mut db)
                .await
                .map_err(|_| AuthError::SyncStorageUnavailable)?;
            return Ok(None);
        }
        Outcome::Unchanged => match cached {
            Some(row) => (row.bytes, row.etag),
            None => return Ok(None),
        },
        Outcome::Image(bytes, etag) => (bytes, etag),
    };
    let output = data_url(&bytes);
    let now = clock()?;
    let mut db = open_database(&path).await?;
    sqlx::query(
        "INSERT INTO local_artwork_cache VALUES (?,?,?,?,?)
        ON CONFLICT(cache_key) DO UPDATE SET bytes=excluded.bytes,etag=excluded.etag,
        expires_at=excluded.expires_at,observed_at=excluded.observed_at",
    )
    .bind(key)
    .bind(bytes)
    .bind(etag)
    .bind(now.saturating_add(TTL))
    .bind(now)
    .execute(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    // Hard upper bound: 256 entries, each <= 256 KiB.
    sqlx::query("DELETE FROM local_artwork_cache WHERE cache_key IN
        (SELECT cache_key FROM local_artwork_cache ORDER BY observed_at DESC,cache_key LIMIT -1 OFFSET 256)")
        .execute(&mut db).await.map_err(|_|AuthError::SyncStorageUnavailable)?;
    Ok(output)
}

enum Outcome {
    Unavailable,
    Denied,
    Missing,
    Unchanged,
    Image(Vec<u8>, Option<String>),
}

async fn fetch(request: reqwest::RequestBuilder) -> Outcome {
    let Ok(mut response) = request.send().await else {
        return Outcome::Unavailable;
    };
    match response.status() {
        StatusCode::NOT_MODIFIED => return Outcome::Unchanged,
        StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => return Outcome::Missing,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Outcome::Denied,
        StatusCode::OK => {}
        _ => return Outcome::Unavailable,
    }
    if response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        != Some("image/webp")
        || response
            .content_length()
            .is_some_and(|size| size > LIMIT as u64)
    {
        return Outcome::Unavailable;
    }
    let etag = response
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.len() <= 80)
        .map(str::to_owned);
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= LIMIT.saturating_sub(bytes.len()) => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            _ => return Outcome::Unavailable,
        }
    }
    if valid(&bytes) {
        Outcome::Image(bytes, etag)
    } else {
        Outcome::Unavailable
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_webp_and_inconsistent_size() {
        assert!(data_url(b"<html>bad</html>").is_none());
        assert!(data_url(b"RIFF\x05\0\0\0WEBP").is_none());
        assert!(data_url(b"RIFF\x04\0\0\0WEBP").is_some());
    }
}
