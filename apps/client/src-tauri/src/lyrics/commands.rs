//! Profile-bound lyrics commands. Cached text is never sent to the server.
use std::time::Instant;

use serde::Serialize;
use tauri::{command, State};
use uuid::Uuid;

use crate::{auth::AuthClient, library::lyrics_profile::LyricsProfile};

use super::{
    cache, lookup, provider::LyricsProvider, service::LyricsService, timing, LyricsError,
    LyricsFormat, LyricsQuery, LyricsText,
};

#[derive(Debug, Clone, Serialize)]
pub struct NativeLyricsResponse {
    pub text: Option<LyricsText>,
    pub error: Option<LyricsError>,
    pub cached: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<&'static str>,
}

#[command]
pub async fn lyrics_resolve(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    recording_id: Option<Uuid>,
    query: LyricsQuery,
) -> Result<NativeLyricsResponse, LyricsError> {
    Ok(match resolve(&auth, &service, recording_id, &query).await {
        Ok((text, cached, provider)) => NativeLyricsResponse {
            text: Some(text),
            error: None,
            cached,
            provider,
        },
        Err(LyricsError::LyricsNotFound) => NativeLyricsResponse {
            text: None,
            error: None,
            cached: false,
            provider: None,
        },
        Err(error) => NativeLyricsResponse {
            text: None,
            error: Some(error),
            cached: false,
            provider: None,
        },
    })
}

async fn resolve(
    auth: &AuthClient,
    service: &LyricsService,
    recording_id: Option<Uuid>,
    query: &LyricsQuery,
) -> Result<(LyricsText, bool, Option<&'static str>), LyricsError> {
    let policy = service.adapter.policy();
    let profile = LyricsProfile::open(auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let scope = profile.scope.clone();
    drop(profile);
    // Recheck the cache after acquiring the single-flight gate. Playback and
    // library backfill must not fetch the same recording concurrently.
    let _resolution = service.resolution.lock().await;
    let mut profile = LyricsProfile::open(auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let mut previous = None;
    let mut check = None;
    let mut deferred = None;
    if let Some(recording) = recording_id {
        previous = match cache::read_profile(&mut profile, recording, policy, Some(query)).await {
            Ok(text) => text,
            Err(_) => {
                eprintln!("Lyrics: local cache read failed");
                None
            }
        };
        if let Some(text) = previous
            .as_ref()
            .filter(|text| text.format == LyricsFormat::Lrc)
        {
            return Ok((text.clone(), true, None));
        }
        check = lookup::read(&mut profile.database, recording, &policy.name, query).await;
        if check.as_ref().is_some_and(lookup::Check::manually_missing) {
            return previous
                .map(|text| (text, true, None))
                .ok_or(LyricsError::LyricsNotFound);
        }
        if let Some(entry) = check
            .as_ref()
            .filter(|entry| entry.next_attempt_at > lookup::now())
        {
            if let Some(text) = previous.as_ref() {
                return Ok((text.clone(), true, None));
            }
            deferred = Some(entry.error());
        }
        if let Some(text) = previous.as_ref().filter(|_| check.is_none()) {
            lookup::save(
                &mut profile.database,
                recording,
                &policy.name,
                query,
                "plain",
                None,
            )
            .await;
            return Ok((text.clone(), true, None));
        }
    }
    drop(profile);
    let started = Instant::now();
    let shared = if let Some(recording) = recording_id.filter(|_| policy.can_read_offline()) {
        crate::library::lyrics_storage::fetch(auth, &scope, recording, query).await
    } else {
        None
    };
    let result = if let Some(resolved) = shared {
        Ok(resolved)
    } else {
        let snapshot = crate::music::central_policy::fresh(auth).await;
        let red_first = service.lrc_red_first(&snapshot);
        let mut red_error = None;
        if red_first {
            match service.resolve_lrc_red(query, &snapshot).await {
                Ok(candidate) => {
                    LyricsProfile::open(auth, Some(&scope))
                        .await
                        .map_err(|_| LyricsError::LyricsUnavailable)?;
                    return Ok((candidate.text, false, Some("lrc_red")));
                }
                Err(failure) => red_error = Some(failure),
            }
        }
        let primary = if let Some(error) = deferred {
            Err(error)
        } else {
            service.network_check(Some(&snapshot))
        };
        let result = if primary.is_ok() {
            Some(service.resolve_detailed(query, Some(&snapshot)).await)
        } else {
            None
        };
        if !red_first && result.as_ref().is_none_or(Result::is_err) {
            match service.resolve_lrc_red(query, &snapshot).await {
                Ok(candidate) => {
                    LyricsProfile::open(auth, Some(&scope))
                        .await
                        .map_err(|_| LyricsError::LyricsUnavailable)?;
                    return Ok((candidate.text, false, Some("lrc_red")));
                }
                Err(failure) => red_error = Some(failure),
            }
        }
        if let Some(failure) = red_error.filter(|failure| {
            !matches!(
                failure.error,
                LyricsError::LyricsProviderDisabled | LyricsError::LyricsNotFound
            )
        }) {
            eprintln!("Lyrics: lrc.red {}", failure.reason);
            if result.is_none() && previous.is_none() {
                return Err(failure.error);
            }
        }
        match result {
            Some(result) => result,
            None => {
                return previous
                    .map(|text| (text, true, None))
                    .ok_or_else(|| primary.err().unwrap_or(LyricsError::LyricsNotFound))
            }
        }
    };
    // A logout or profile switch while HTTP was in flight must not disclose
    // the old user's result or write it into another account's cache.
    let mut profile = LyricsProfile::open(auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let resolved = match result {
        Ok(resolved) => resolved,
        Err(failure) => {
            if let Some(recording) = recording_id {
                let status = match failure.error {
                    LyricsError::LyricsNotFound if previous.is_some() => "plain",
                    LyricsError::LyricsNotFound => "missing",
                    _ => "retry",
                };
                lookup::save_with_reason(
                    &mut profile.database,
                    recording,
                    &policy.name,
                    query,
                    status,
                    check.as_ref(),
                    (status == "retry").then_some(failure.reason),
                )
                .await?;
                if status == "missing" {
                    let device = profile.scope.device;
                    timing::record(&mut profile.database, device, recording, started).await;
                }
            }
            return previous.map(|text| (text, true, None)).ok_or(failure.error);
        }
    };
    let cached = if let Some(recording) = recording_id.filter(|_| policy.can_read_offline()) {
        match cache::write_profile(&mut profile, recording, policy, query, &resolved).await {
            Ok(()) => {
                if resolved.text.format == LyricsFormat::Plain {
                    lookup::save(
                        &mut profile.database,
                        recording,
                        &policy.name,
                        query,
                        "plain",
                        None,
                    )
                    .await;
                }
                if resolved.text.format == LyricsFormat::Lrc {
                    // A previous failure is obsolete once a durable LRC exists.
                    let _ = sqlx::query(
                        "DELETE FROM lyrics_checks WHERE recording_id=? AND provider=?",
                    )
                    .bind(recording.to_string())
                    .bind(&policy.name)
                    .execute(&mut profile.database)
                    .await;
                }
                let device = profile.scope.device;
                timing::record(&mut profile.database, device, recording, started).await;
                true
            }
            Err(_) => {
                eprintln!("Lyrics: local cache write failed");
                lookup::save_with_reason(
                    &mut profile.database,
                    recording,
                    &policy.name,
                    query,
                    "retry",
                    check.as_ref(),
                    Some("cache_write"),
                )
                .await?;
                false
            }
        }
    } else {
        false
    };
    Ok((resolved.text, cached, None))
}

#[command]
pub async fn lyrics_offline_cache(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    recording_id: Uuid,
) -> Result<Option<LyricsText>, LyricsError> {
    let mut profile = LyricsProfile::open(&auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    cache::read_profile(&mut profile, recording_id, service.adapter.policy(), None).await
}
