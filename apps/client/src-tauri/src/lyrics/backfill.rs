//! Select actual background work before publishing a searching indicator.
use serde::{Deserialize, Serialize};
use tauri::{command, State};
use uuid::Uuid;

use crate::{auth::AuthClient, library::lyrics_profile::LyricsProfile};

use super::{
    cache, lookup, provider::LyricsProvider, service::LyricsService, LyricsError, LyricsFormat,
    LyricsQuery,
};

const MAX_BATCH: usize = 40;
const POLICY_RETRY_MS: u64 = 30_000;

#[derive(Deserialize)]
pub struct Candidate {
    recording_id: Uuid,
    query: LyricsQuery,
}

#[derive(Serialize)]
pub struct Plan {
    // One deadline for each skipped candidate, in input order. The first
    // candidate not represented here is the next real job (if wait_ms is 0).
    deferred_until: Vec<i64>,
    wait_ms: u64,
}

fn deferred_until(
    format: Option<LyricsFormat>,
    check: Option<&lookup::Check>,
    now: i64,
) -> Option<i64> {
    if format == Some(LyricsFormat::Lrc) {
        return Some(i64::MAX);
    }
    check
        .filter(|entry| entry.next_attempt_at > now)
        .map(|entry| entry.next_attempt_at)
}

#[command]
pub async fn lyrics_backfill_plan(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    candidates: Vec<Candidate>,
) -> Result<Plan, LyricsError> {
    if candidates.len() > MAX_BATCH {
        return Err(LyricsError::LyricsUnavailable);
    }
    let profile = LyricsProfile::open(&auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let scope = profile.scope.clone();
    drop(profile);
    let snapshot = crate::music::central_policy::fresh(&auth).await;
    let _resolution = service.resolution.lock().await;
    let mut profile = LyricsProfile::open(&auth, Some(&scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let policy = service.adapter.policy();
    let mut plan = Plan {
        deferred_until: Vec::new(),
        wait_ms: 0,
    };
    for candidate in candidates {
        let recording = candidate.recording_id;
        let query = &candidate.query;
        // Reconcile sidecars as well as the database, including files
        // downloaded after lyrics were already cached during playback.
        let invalid_metadata = matches!(
            service.adapter.request_url(query),
            Err(LyricsError::LyricsUnavailable)
        );
        let cache_query = (!invalid_metadata).then_some(query);
        let previous = cache::read_profile(&mut profile, recording, policy, cache_query)
            .await
            .ok()
            .flatten();
        let format = previous.as_ref().map(|text| text.format);
        let check = lookup::read(&mut profile.database, recording, &policy.name, query).await;
        if let Some(deadline) = deferred_until(format, check.as_ref(), lookup::now()) {
            plan.deferred_until.push(deadline);
            continue;
        }
        if format == Some(LyricsFormat::Plain) && check.is_none() {
            lookup::save(
                &mut profile.database,
                recording,
                &policy.name,
                query,
                "plain",
                None,
            )
            .await;
            if let Some(check) =
                lookup::read(&mut profile.database, recording, &policy.name, query).await
            {
                plan.deferred_until.push(check.next_attempt_at);
                continue;
            }
        }
        if service.network_check(Some(&snapshot)).is_err() {
            // A policy change may make this candidate eligible again. Do not
            // turn a disabled provider into missing lyrics or a durable error.
            plan.wait_ms = POLICY_RETRY_MS;
            break;
        }
        if invalid_metadata {
            lookup::save_with_reason(
                &mut profile.database,
                recording,
                &policy.name,
                query,
                "retry",
                check.as_ref(),
                Some("metadata"),
            )
            .await?;
            let saved = lookup::read(&mut profile.database, recording, &policy.name, query)
                .await
                .ok_or(LyricsError::LyricsUnavailable)?;
            plan.deferred_until.push(saved.next_attempt_at);
            continue;
        }
        let delay = service.request_delay(query).await;
        plan.wait_ms = delay.as_millis().min(u64::MAX as u128) as u64;
        if !delay.is_zero() {
            plan.wait_ms = plan.wait_ms.max(1);
        }
        break;
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_and_deferred_tracks_are_not_search_jobs() {
        let mut check = lookup::Check {
            status: "retry".into(),
            next_attempt_at: 60_000,
            failures: 1,
        };
        assert_eq!(deferred_until(None, Some(&check), 100), Some(60_000));
        assert_eq!(deferred_until(None, Some(&check), 60_000), None);
        check.status = "missing".into();
        assert_eq!(deferred_until(None, Some(&check), 100), Some(60_000));
        assert_eq!(
            deferred_until(Some(LyricsFormat::Lrc), None, 100),
            Some(i64::MAX)
        );
        assert_eq!(deferred_until(None, None, 100), None);
        assert_eq!(
            deferred_until(Some(LyricsFormat::Plain), Some(&check), 60_000),
            None
        );
    }
}
