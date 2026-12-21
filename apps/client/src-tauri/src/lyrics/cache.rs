//! Local profile cache. Stored rights and current provider policy must agree.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use meowwave_native_music::lyrics::candidate::{self, CandidateMetadata};

use super::provider::{CachePolicy, LicensePolicy, ProviderPolicy, ResolvedLyrics};
use super::{LyricsError, LyricsQuery, LyricsText};
use crate::library::lyrics_profile::LyricsProfile;

#[cfg(windows)]
mod managed;
mod variants;
pub(super) use variants::{read_variants, retain_variant};

const VERSION: &str = "2";
const LOCALE: &str = "und";
const MAX_ENTRY: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    query: LyricsQuery,
    text: LyricsText,
    original: String,
    rights: LicensePolicy,
    #[serde(
        default,
        deserialize_with = "candidate::deserialize_optional",
        skip_serializing_if = "Option::is_none"
    )]
    metadata: Option<CandidateMetadata>,
}

fn now_ms() -> Result<u64, LyricsError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .ok_or(LyricsError::LyricsUnavailable)
}

async fn read_entry(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: Option<&LyricsQuery>,
) -> Result<Option<Entry>, LyricsError> {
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
    if payload.len() > MAX_ENTRY {
        return Ok(None);
    }
    let mut entry: Entry =
        serde_json::from_str(&payload).map_err(|_| LyricsError::LyricsUnavailable)?;
    if !entry.valid(query) || offset_ms != entry.text.offset_ms {
        return Ok(None);
    }
    entry.retain_metadata(recording, &policy.name);
    Ok(Some(entry))
}

impl Entry {
    fn from_resolved(
        recording: Uuid,
        policy: &ProviderPolicy,
        query: &LyricsQuery,
        resolved: &ResolvedLyrics,
    ) -> Self {
        Self {
            query: query.clone(),
            text: resolved.text.clone(),
            original: resolved.original.clone(),
            rights: policy.license.clone(),
            metadata: resolved.scoped_metadata(
                &policy.name,
                &recording.to_string(),
                None,
                query.duration_ms,
            ),
        }
    }

    fn retain_metadata(&mut self, recording: Uuid, provider: &str) {
        self.metadata = self.metadata.take().filter(|metadata| {
            metadata.recording_id.as_deref() == Some(recording.to_string().as_str())
                && metadata.asset_id.is_none()
                && metadata.valid(provider, &self.text, self.query.duration_ms)
        });
    }

    fn valid(&self, query: Option<&LyricsQuery>) -> bool {
        self.rights.allow_display
            && self.rights.allow_cache
            && self.rights.allow_offline
            && !self.text.lines.is_empty()
            && query.is_none_or(|query| query == &self.query)
    }
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: Option<&LyricsQuery>,
) -> Result<Option<LyricsText>, LyricsError> {
    Ok(read_entry(db, recording, policy, query)
        .await?
        .map(|entry| entry.text))
}

/// Resolve only an existing profile cache record. The edit path never heals
/// or overwrites an original sidecar and never contacts a lyrics provider.
#[cfg(windows)]
pub(super) async fn read_durable_candidate(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
) -> Option<ResolvedLyrics> {
    let entry = read_entry(&mut profile.database, recording, policy, Some(query))
        .await
        .ok()??;
    Some(ResolvedLyrics {
        text: entry.text,
        original: entry.original,
        metadata: entry.metadata,
    })
}

pub(crate) async fn read_profile(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: Option<&LyricsQuery>,
) -> Result<Option<LyricsText>, LyricsError> {
    Ok(read_candidate(profile, recording, policy, query)
        .await?
        .map(|entry| entry.text))
}

pub(super) async fn read_candidate(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: Option<&LyricsQuery>,
) -> Result<Option<ResolvedLyrics>, LyricsError> {
    let entry = read_entry(&mut profile.database, recording, policy, query).await?;
    #[cfg(windows)]
    if policy.can_read_offline() && policy.cache_policy == CachePolicy::Permanent {
        if let Some(audio) = crate::library::local_audio::lyrics::audio_path(
            &mut profile.database,
            &profile.path,
            recording,
        )
        .await
        {
            if let Some(entry) = entry.as_ref() {
                managed::save(audio, recording, &policy.name, entry).await;
            } else if let Some(entry) =
                managed::restore(audio, recording, &policy.name, query).await
            {
                let resolved = ResolvedLyrics {
                    text: entry.text.clone(),
                    original: entry.original,
                    metadata: entry.metadata,
                };
                let _ = write(
                    &mut profile.database,
                    recording,
                    policy,
                    &entry.query,
                    &resolved,
                )
                .await;
                return Ok(Some(resolved));
            }
        }
    }
    Ok(entry.map(|entry| ResolvedLyrics {
        text: entry.text,
        original: entry.original,
        metadata: entry.metadata,
    }))
}

pub(crate) async fn write_profile(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    resolved: &ResolvedLyrics,
) -> Result<(), LyricsError> {
    write(&mut profile.database, recording, policy, query, resolved).await?;
    #[cfg(windows)]
    if policy.can_read_offline() && policy.cache_policy == CachePolicy::Permanent {
        if let Some(audio) = crate::library::local_audio::lyrics::audio_path(
            &mut profile.database,
            &profile.path,
            recording,
        )
        .await
        {
            let entry = Entry::from_resolved(recording, policy, query, resolved);
            managed::save(audio, recording, &policy.name, &entry).await;
        }
    }
    #[cfg(windows)]
    if policy.can_read_offline() {
        profile
            .wake
            .notice(crate::profile_work::wake::Lane::LyricsOffer);
    }
    Ok(())
}

pub(crate) async fn write(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    resolved: &ResolvedLyrics,
) -> Result<(), LyricsError> {
    write_version(db, recording, policy, query, resolved, VERSION).await
}

async fn write_version(
    db: &mut SqliteConnection,
    recording: Uuid,
    policy: &ProviderPolicy,
    query: &LyricsQuery,
    resolved: &ResolvedLyrics,
    version: &str,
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
    let payload = serde_json::to_string(&Entry::from_resolved(recording, policy, query, resolved))
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    if payload.len() > MAX_ENTRY {
        return Err(LyricsError::LyricsUnavailable);
    }
    sqlx::query(
        "INSERT INTO text_cache (recording_id, provider, locale, version, payload, expires_at, offset_ms)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(recording_id, provider, locale, version) DO UPDATE SET
         payload = excluded.payload, expires_at = excluded.expires_at, offset_ms = excluded.offset_ms",
    )
    .bind(recording.to_string())
    .bind(&policy.name)
    .bind(LOCALE)
    .bind(version)
    .bind(payload)
    .bind(expires_at)
    .bind(resolved.text.offset_ms)
    .execute(db)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(())
}

// Export only a previously permitted, revalidated provider response. This
// path never invokes a provider and never exposes the profile cache to the UI.
#[cfg(windows)]
pub(crate) async fn upload_original(
    profile: &mut LyricsProfile<'_>,
    recording: Uuid,
    query: &LyricsQuery,
) -> Option<ResolvedLyrics> {
    use meowwave_native_music::lyrics::lrclib::{lrclib_provider, LrclibAdapter};

    let policy = lrclib_provider(false);
    let linked: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?1 UNION SELECT r.entity_id FROM cached_entities r
           JOIN linked l ON json_extract(r.payload,'$.recording_id')=l.id
           WHERE r.kind='recording_redirect'
         ) SELECT id FROM linked ORDER BY id<>?1,id LIMIT 128",
    )
    .bind(recording.to_string())
    .fetch_all(&mut profile.database)
    .await
    .ok()?;
    for id in linked {
        let Ok(id) = Uuid::parse_str(&id) else {
            continue;
        };
        let entry = read_entry(&mut profile.database, id, &policy, None)
            .await
            .ok()
            .flatten();
        let entry = if entry.is_some() {
            entry
        } else if let Some(audio) = crate::library::local_audio::lyrics::audio_path(
            &mut profile.database,
            &profile.path,
            id,
        )
        .await
        {
            managed::restore(audio, id, &policy.name, None).await
        } else {
            None
        };
        let Some(entry) = entry else { continue };
        let Ok(resolved) = LrclibAdapter::decode_original(query, &entry.original) else {
            continue;
        };
        if resolved.text.format == entry.text.format {
            return Some(resolved);
        }
    }
    None
}

#[cfg(test)]
mod tests;
