//! Local profile cache. Stored rights and current provider policy must agree.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use super::provider::{CachePolicy, LicensePolicy, ProviderPolicy, ResolvedLyrics};
use super::{LyricsError, LyricsQuery, LyricsText};

const VERSION: &str = "2";
const LOCALE: &str = "und";

#[derive(Serialize, Deserialize)]
struct Entry {
    query: LyricsQuery,
    text: LyricsText,
    original: String,
    rights: LicensePolicy,
}

fn now_ms() -> Result<u64, LyricsError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .ok_or(LyricsError::LyricsUnavailable)
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: Option<&LyricsQuery>,
) -> Result<Option<LyricsText>, LyricsError> {
    if !policy.can_read_offline() {
        return Ok(None);
    }
    let row: Option<(String, Option<i64>, i64)> = sqlx::query_as(
        "SELECT payload, expires_at, offset_ms FROM text_cache
         WHERE recording_id = ? AND provider = ? AND locale = ? AND version = ?",
    )
    .bind(recording.to_string())
    .bind(&policy.name)
    .bind(LOCALE)
    .bind(VERSION)
    .fetch_optional(&mut *db)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    let Some((payload, expires_at, offset_ms)) = row else {
        return Ok(None);
    };
    let now = now_ms()?;
    let expires_at = expires_at
        .map(u64::try_from)
        .transpose()
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    if expires_at.is_some_and(|expiry| expiry <= now) || !policy.cache_is_valid(expires_at, now) {
        return Ok(None);
    }
    let entry: Entry =
        serde_json::from_str(&payload).map_err(|_| LyricsError::LyricsUnavailable)?;
    if !entry.rights.allow_display
        || !entry.rights.allow_cache
        || !entry.rights.allow_offline
        || query.is_some_and(|query| query != &entry.query)
        || offset_ms != entry.text.offset_ms
    {
        return Ok(None);
    }
    Ok(Some(entry.text))
}

pub(crate) async fn write(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    resolved: &ResolvedLyrics,
) -> Result<(), LyricsError> {
    if !policy.can_read_offline() {
        return Ok(());
    }
    let expires_at = match policy.cache_policy {
        CachePolicy::Permanent => None,
        CachePolicy::Ttl(ttl) => Some(
            now_ms()?
                .checked_add(ttl)
                .and_then(|expiry| i64::try_from(expiry).ok())
                .ok_or(LyricsError::LyricsUnavailable)?,
        ),
    };
    let payload = serde_json::to_string(&Entry {
        query: query.clone(),
        text: resolved.text.clone(),
        original: resolved.original.clone(),
        rights: policy.license.clone(),
    })
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    sqlx::query(
        "INSERT INTO text_cache (recording_id, provider, locale, version, payload, expires_at, offset_ms)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(recording_id, provider, locale, version) DO UPDATE SET
         payload = excluded.payload, expires_at = excluded.expires_at, offset_ms = excluded.offset_ms",
    )
    .bind(recording.to_string())
    .bind(&policy.name)
    .bind(LOCALE)
    .bind(VERSION)
    .bind(payload)
    .bind(expires_at)
    .bind(resolved.text.offset_ms)
    .execute(db)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(())
}

#[cfg(test)]
mod tests;
