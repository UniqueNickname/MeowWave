use std::time::Instant;

use meowwave_native_music::{
    lyrics::{provider::ResolvedLyrics, service::ResolveFailure, tournament},
    provider_registry::central::{SourceId, SourceOperation},
};

use super::{
    variants::{Selection, Variant},
    *,
};
use crate::{
    library::local_profile::LocalScope,
    lyrics::{timing, LyricsFormat},
};

pub(super) type Result = std::result::Result<Selection, LyricsError>;

struct Choice {
    source: &'static str,
    value: ResolvedLyrics,
    persisted: bool,
}

pub(super) async fn resolve(
    auth: &AuthClient,
    service: &LyricsService,
    scope: &LocalScope,
    recording_id: Option<Uuid>,
    query: &LyricsQuery,
) -> Result {
    let policy = service.adapter.policy();
    let _resolution = service.resolution.lock().await;
    let mut profile = open(auth, scope).await?;
    let mut previous = None;
    let mut check = None;
    if let Some(recording) = recording_id {
        previous = cache::read_candidate(&mut profile, recording, policy, Some(query))
            .await
            .unwrap_or_else(|_| {
                eprintln!("Lyrics: local cache read failed");
                None
            });
        check = lookup::read(&mut profile.database, recording, &policy.name, query).await;
        if check.as_ref().is_some_and(lookup::Check::manually_missing) {
            return previous
                .map(|entry| Selection::new(Variant::new("lrclib", entry, true, false, query), []))
                .ok_or(LyricsError::LyricsNotFound);
        }
        if check.is_none()
            && previous
                .as_ref()
                .is_some_and(|entry| entry.text.format == LyricsFormat::Plain)
        {
            lookup::save(
                &mut profile.database,
                recording,
                &policy.name,
                query,
                "plain",
                None,
            )
            .await;
            check = lookup::read(&mut profile.database, recording, &policy.name, query).await;
        }
    }
    let now = lookup::now();
    let deferred = check.as_ref().filter(|entry| entry.next_attempt_at > now);
    let ready = previous
        .as_ref()
        .is_some_and(|entry| entry.text.format == LyricsFormat::Lrc);
    let have_previous = previous.is_some();
    let local_only = (ready || have_previous && deferred.is_some()) && !service.lrc_red_available();
    let mut choices = Vec::with_capacity(6);
    if let Some(value) = previous {
        choices.push(Choice {
            source: "lrclib",
            value,
            persisted: true,
        });
    }
    if let Some(recording) = recording_id {
        for value in cache::read_variants(&mut profile, recording, policy, query).await {
            if !choices.iter().any(|choice| choice.value.text == value.text) {
                choices.push(Choice {
                    source: "lrclib",
                    value,
                    persisted: true,
                });
            }
        }
    }
    drop(profile);

    let started = Instant::now();
    let shared = if have_previous {
        None
    } else if let Some(recording) = recording_id.filter(|_| policy.can_read_offline()) {
        crate::library::lyrics_storage::fetch(auth, scope, recording, query).await
    } else {
        None
    };
    let supplied = shared.is_some();
    if let Some(value) = shared {
        choices.push(Choice {
            source: "lrclib",
            value,
            persisted: false,
        });
    }
    let snapshot = if local_only {
        meowwave_native_music::provider_registry::central::SourceSnapshot::unavailable()
    } else {
        crate::music::central_policy::fresh(auth).await
    };
    let plan = service.foreground_order(&snapshot, !ready && !supplied && deferred.is_none());
    if std::env::var_os("MEOWWAVE_METADATA_DEBUG").is_some() {
        let lrclib = if ready || supplied {
            "verified_local"
        } else if deferred.is_some() {
            "retry_deadline"
        } else if service.network_check(Some(&snapshot)).is_ok() {
            "scheduled"
        } else {
            "policy_or_installation"
        };
        let red = if !service.lrc_red_available() {
            "missing_contact"
        } else if !snapshot.allows(SourceOperation::Lyrics, SourceId::LrcRed) {
            "policy"
        } else {
            "scheduled"
        };
        eprintln!(
            "Lyrics: tournament v{} plan lrclib={lrclib} lrc_red={red}",
            tournament::REVISION
        );
    }
    let mut lrclib_failure = None;
    let mut red_failure = None;
    let mut attempted = false;
    for (source, _) in plan {
        // Reject a profile switch between attempts and keep existing request
        // timeouts, per-transport limits and administrative priorities.
        open(auth, scope).await?;
        let (label, result) = match source {
            SourceId::Lrclib => {
                attempted = true;
                (
                    "lrclib",
                    service.resolve_detailed(query, Some(&snapshot)).await,
                )
            }
            SourceId::LrcRed => ("lrc_red", service.resolve_lrc_red(query, &snapshot).await),
            _ => continue,
        };
        match result {
            Ok(value) => choices.push(Choice {
                source: label,
                value,
                persisted: false,
            }),
            Err(failure) => {
                if label == "lrclib" {
                    lrclib_failure = Some(failure);
                } else {
                    red_failure = Some(failure);
                }
            }
        }
    }
    if let Some(failure) = red_failure.as_ref() {
        eprintln!(
            "Lyrics: tournament v{} lrc.red {}",
            tournament::REVISION,
            failure.reason
        );
    }
    let inputs: Vec<_> = choices
        .iter()
        .map(|choice| {
            let id = if choice.source == "lrc_red" {
                SourceId::LrcRed
            } else {
                SourceId::Lrclib
            };
            tournament::Input {
                provider: choice.source,
                priority: snapshot
                    .rule(SourceOperation::Lyrics, id)
                    .map_or(u8::MAX, |rule| rule.priority),
                resolved: &choice.value,
            }
        })
        .collect();
    let decision = tournament::select(&inputs, query);
    for &(index, reason) in &decision.rejected {
        eprintln!(
            "Lyrics: tournament v{} {} {}",
            tournament::REVISION,
            choices[index].source,
            reason.code()
        );
    }
    for &index in &decision.invalid_timing {
        eprintln!(
            "Lyrics: tournament v{} {} invalid_timing",
            tournament::REVISION,
            choices[index].source
        );
    }
    let mut profile = open(auth, scope).await?;
    let mut wrote = None;
    if let Some(recording) = recording_id {
        let eligible = choices.iter().enumerate().rev().find(|(index, choice)| {
            choice.source == "lrclib"
                && !choice.persisted
                && !decision.invalid_timing.contains(index)
                && !decision
                    .rejected
                    .iter()
                    .any(|(rejected, _)| rejected == index)
        });
        if let Some((index, candidate)) = eligible {
            if policy.can_read_offline() {
                let mut written = false;
                // Retain the previously verified exact-query candidate before
                // updating the provider's backward-compatible current slot.
                for choice in &choices {
                    if choice.source == "lrclib" && choice.persisted {
                        let _ = cache::retain_variant(
                            &mut profile,
                            recording,
                            policy,
                            query,
                            &choice.value,
                        )
                        .await;
                    }
                }
                match cache::write_profile(&mut profile, recording, policy, query, &candidate.value)
                    .await
                {
                    Ok(()) => {
                        let _ = cache::retain_variant(
                            &mut profile,
                            recording,
                            policy,
                            query,
                            &candidate.value,
                        )
                        .await;
                        if candidate.value.text.format == LyricsFormat::Plain {
                            lookup::save(
                                &mut profile.database,
                                recording,
                                &policy.name,
                                query,
                                "plain",
                                None,
                            )
                            .await;
                        } else {
                            let _ = sqlx::query(
                                "DELETE FROM lyrics_checks WHERE recording_id=? AND provider=?",
                            )
                            .bind(recording.to_string())
                            .bind(&policy.name)
                            .execute(&mut profile.database)
                            .await;
                            timing::record(&mut profile.database, scope.device, recording, started)
                                .await;
                            written = true;
                        }
                    }
                    Err(_) => {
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
                    }
                }
                wrote = written.then_some(index);
            }
        } else if attempted {
            let failure = lrclib_failure.as_ref();
            let status = match failure.map(|failure| failure.error) {
                Some(LyricsError::LyricsNotFound) if have_previous => "plain",
                Some(LyricsError::LyricsNotFound) => "missing",
                _ => "retry",
            };
            lookup::save_with_reason(
                &mut profile.database,
                recording,
                &policy.name,
                query,
                status,
                check.as_ref(),
                (status == "retry").then_some(failure.map_or("candidate_rejected", |f| f.reason)),
            )
            .await?;
            if status == "missing" {
                timing::record(&mut profile.database, scope.device, recording, started).await;
            }
        }
    }
    if let Some(index) = decision.index {
        let mut selected = None;
        let mut alternatives = Vec::new();
        for (i, choice) in choices.into_iter().enumerate() {
            if decision.rejected.iter().any(|(rejected, _)| *rejected == i) {
                continue;
            }
            let variant = Variant::new(
                choice.source,
                choice.value,
                choice.persisted || wrote == Some(i),
                decision.invalid_timing.contains(&i),
                query,
            );
            if i == index {
                selected = Some(variant);
            } else {
                alternatives.push(variant);
            }
        }
        return selected
            .map(|winner| Selection::new(winner, alternatives))
            .ok_or(LyricsError::LyricsFormatUnsupported);
    }
    Err(error(
        lrclib_failure.as_ref(),
        red_failure.as_ref(),
        deferred,
        service.network_check(Some(&snapshot)),
    ))
}

async fn open<'a>(
    auth: &'a AuthClient,
    scope: &LocalScope,
) -> std::result::Result<LyricsProfile<'a>, LyricsError> {
    LyricsProfile::open(auth, Some(scope))
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)
}

fn error(
    lrclib: Option<&ResolveFailure>,
    red: Option<&ResolveFailure>,
    deferred: Option<&lookup::Check>,
    gate: std::result::Result<(), LyricsError>,
) -> LyricsError {
    for failure in [lrclib, red].into_iter().flatten() {
        if !matches!(
            failure.error,
            LyricsError::LyricsNotFound | LyricsError::LyricsProviderDisabled
        ) {
            return failure.error;
        }
    }
    if let Some(check) = deferred {
        return check.error();
    }
    if [lrclib, red]
        .into_iter()
        .flatten()
        .any(|failure| failure.error == LyricsError::LyricsNotFound)
    {
        return LyricsError::LyricsNotFound;
    }
    gate.err().unwrap_or(LyricsError::LyricsFormatUnsupported)
}
