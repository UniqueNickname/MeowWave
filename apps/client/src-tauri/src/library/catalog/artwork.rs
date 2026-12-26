use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, StatusCode};
use serde::Deserialize;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};
use crate::{
    auth::endpoint,
    library::profile_db::{open_database, profile_path},
};

pub(crate) mod discovery;
pub(crate) mod files;
pub(crate) mod manual;
pub(crate) mod shared;

const LIMIT: usize = 262_144;
const MAX_STALE: i64 = 30 * 86_400_000;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Artist,
    Recording,
    Release,
}

impl Kind {
    fn plural(&self) -> &'static str {
        match self {
            Self::Artist => "artists",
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
    local_only: Option<bool>,
    images: State<'_, discovery::DiscoveryArtwork>,
) -> Result<Option<String>, AuthError> {
    let target = match kind {
        Kind::Artist => manual::Target::artist(id),
        Kind::Release => manual::Target::release(id),
        Kind::Recording => manual::Target::recording(id),
    };
    let selected = manual::display(
        &state,
        target,
        local_only == Some(true),
        full_size == Some(true),
    )
    .await?;
    if selected.artwork.is_some() || selected.locked {
        return Ok(selected.artwork);
    }
    if local_only == Some(true) {
        let scope = crate::library::local_profile::profile_scope(&state).await?;
        return local_image(&state, &scope, &format!("{}/{id}", kind.plural())).await;
    }
    if full_size == Some(true) && matches!(&kind, Kind::Release) {
        if let Some(image) = shared::get(&state, id).await? {
            return Ok(Some(image));
        }
    }
    if matches!(&kind, Kind::Recording) {
        let scope = crate::library::local_profile::profile_scope(&state).await?;
        if let Some(image) = local_image(&state, &scope, &format!("recordings/{id}")).await? {
            return Ok(Some(image));
        }
        if let Ok(Some(image)) = super::display_metadata::artwork(&state, &images, id).await {
            crate::library::local_profile::hold_profile_scope(&state, &scope).await?;
            return Ok(Some(image));
        }
        return get(&state, kind, id, Some(&scope), true).await;
    }
    get(&state, kind, id, None, false).await
}

#[cfg(windows)]
pub(crate) async fn download_cover(
    state: &AuthClient,
    scope: &crate::library::local_profile::ProfileScope,
    kind: Kind,
    id: Uuid,
) -> Result<Option<String>, AuthError> {
    get(state, kind, id, Some(scope), false).await
}

async fn get(
    state: &AuthClient,
    kind: Kind,
    id: Uuid,
    expected: Option<&crate::library::local_profile::ProfileScope>,
    local_checked: bool,
) -> Result<Option<String>, AuthError> {
    // Do not hold the session lock or a DB transaction across an optional image request.
    let (origin, user, device, access, path) = {
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        (
            session.origin.clone(),
            session.user.id,
            session.device,
            session.access.clone(),
            profile_path(&state.data_root, &session.origin, session.user.id)?,
        )
    };
    if expected.is_some_and(|scope| scope.path != path || scope.device != device) {
        return Err(AuthError::AuthSessionExpired);
    }
    let key = format!("{}/{id}", kind.plural());
    let scope = crate::library::local_profile::ProfileScope {
        path: path.clone(),
        device,
    };
    let local = if local_checked {
        None
    } else {
        local_image(state, &scope, &key).await?
    };
    if let Some(image) = local {
        return Ok(Some(image));
    }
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
        let current = state.lock_session().await;
        if !current.as_ref().is_some_and(|s| {
            s.origin == origin && s.user.id == user && s.device == device && s.can_read_offline()
        }) {
            return Err(AuthError::AuthSessionExpired);
        }
        drop(current);
        persist(state, &scope, &key, &row.bytes).await?;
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
    let current = state.lock_session().await;
    if !current.as_ref().is_some_and(|s| {
        s.origin == origin && s.user.id == user && s.device == device && s.can_read_offline()
    }) {
        return Err(AuthError::AuthSessionExpired);
    }
    let (bytes, _etag) = match outcome {
        Outcome::Unavailable | Outcome::Unchanged => match cached {
            Some(row) => (row.bytes, row.etag),
            None => return Ok(None),
        },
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
        Outcome::Image(bytes, etag) => (bytes, etag),
    };
    let output = data_url(&bytes);
    // New cache entries are files; the legacy table is read-only during migration.
    drop(current);
    persist(state, &scope, &key, &bytes).await?;
    Ok(output)
}

pub(crate) async fn local_image(
    state: &AuthClient,
    scope: &crate::library::local_profile::ProfileScope,
    key: &str,
) -> Result<Option<String>, AuthError> {
    #[cfg(windows)]
    if let Some(bytes) = crate::library::local_audio::artwork::read(state, scope, key).await {
        crate::library::local_profile::hold_profile_scope(state, scope).await?;
        return Ok(files::data_url(&bytes));
    }
    let path = scope.path.clone();
    let cache_key = key.to_owned();
    let bytes = tauri::async_runtime::spawn_blocking(move || files::cache_read(&path, &cache_key))
        .await
        .ok()
        .flatten();
    crate::library::local_profile::hold_profile_scope(state, scope).await?;
    Ok(bytes.as_deref().and_then(data_url))
}

async fn persist(
    state: &AuthClient,
    scope: &crate::library::local_profile::ProfileScope,
    key: &str,
    bytes: &[u8],
) -> Result<(), AuthError> {
    #[cfg(windows)]
    let saved = crate::library::local_audio::artwork::save(state, scope, key, bytes).await;
    #[cfg(not(windows))]
    let saved = false;
    let _lease = crate::library::local_profile::hold_profile_scope(state, scope).await?;
    let persisted = if saved {
        remove_cached(&scope.path, key).await;
        true
    } else {
        let path = scope.path.clone();
        let key = key.to_owned();
        let bytes = bytes.to_vec();
        tauri::async_runtime::spawn_blocking(move || files::cache_write(&path, &key, &bytes))
            .await
            .unwrap_or(false)
    };
    if persisted {
        let mut db = open_database(&scope.path).await?;
        sqlx::query("DELETE FROM local_artwork_cache WHERE cache_key=?")
            .bind(key)
            .execute(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    Ok(())
}

async fn remove_cached(profile: &std::path::Path, key: &str) {
    let path = profile.to_owned();
    let key = key.to_owned();
    let _ = tauri::async_runtime::spawn_blocking(move || files::cache_remove(&path, &key)).await;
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
