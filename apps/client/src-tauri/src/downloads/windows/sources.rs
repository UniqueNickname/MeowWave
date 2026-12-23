use meowwave_native_music::provider_registry::{central::SourceOperation, policy::SkipReason};
use meowwave_native_music::{
    audio_provenance::{AudioOrigin, AudioProvenance, Delivery, Method},
    search_trace::{self, SearchTrace},
    source_resolution::{
        new_source, ObservedCandidates, SearchPlan, SearchPolicy, CANDIDATES_PER_QUERY,
    },
};

use super::*;
mod diagnostics;
use crate::{
    library::catalog::external::{PlaybackSearch, ResolvedSource, SourceInput},
    library::local_audio::managed::CommitOrigin,
    music::{
        source_settings::statistics::{self, Operation, Outcome},
        MusicError,
    },
};
pub(super) use diagnostics::retry_source;
use diagnostics::source_trace;

pub(super) async fn acquire(
    auth: &AuthClient,
    job: &Arc<Job>,
    mut sources: Vec<ResolvedSource>,
    search: Option<PlaybackSearch>,
) -> Result<(), AudioError> {
    statistics::select(&job.scope);
    let policy =
        crate::music::provider_policy::effective(auth, &job.scope, SourceOperation::Download).await;
    policy.order(&mut sources, |resolved| resolved.source.provider);
    let trace = search
        .as_ref()
        .and_then(|target| {
            SearchTrace::new(
                &target.scope.path,
                &target.title,
                &target.artist,
                Some(target.duration_ms),
            )
        })
        .or_else(|| sources.first().and_then(source_trace));
    if let Some(trace) = &trace {
        trace.record(
            "catalog_download_resolution_started",
            serde_json::json!({"known_sources": sources.len(), "search_allowed": search.is_some()}),
        );
    }
    let mut seen = std::collections::HashSet::new();
    for resolved in &sources {
        seen.insert((
            resolved.source.provider.as_str(),
            resolved.source.external_key.clone(),
        ));
    }
    let mut review_found = false;
    let mut last_error = match download(auth, job, sources, false).await {
        Ok(()) => return Ok(()),
        Err(error) if retry_source(error) => error,
        Err(error) => return Err(error),
    };
    review_found |= last_error == AudioError::DownloadSourceReviewRequired;
    let Some(target) = search else {
        return Err(last_error);
    };
    let aliases = crate::library::catalog::metadata::playback_aliases(auth, &target)
        .await
        .unwrap_or_default();
    let plan = SearchPlan::new(
        &target.artist,
        &target.title,
        target.duration_ms,
        aliases
            .iter()
            .map(|alias| (alias.artist.clone(), alias.title.clone())),
        aliases.iter().find_map(|alias| alias.album_query()),
        SearchPolicy::Download,
    );
    let titles = plan.titles();
    let mut attempted = std::collections::HashSet::new();
    let mut observed = ObservedCandidates::default();
    let mut authentication_required =
        last_error == AudioError::ExternalProviderAuthenticationRequired;
    loop {
        let policy =
            crate::music::provider_policy::effective(auth, &job.scope, SourceOperation::Download)
                .await;
        let Some((provider, query)) = plan.next_permitted_query(&policy, &mut attempted) else {
            plan.trace_skipped(trace.as_ref(), &policy, &attempted, SkipReason::NotPlanned);
            break;
        };
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        job.advance(Phase::Resolving)?;
        let started = std::time::Instant::now();
        let worker_titles = titles.clone();
        let worker = job.clone();
        let worker_trace = trace.clone();
        let results = tauri::async_runtime::spawn_blocking(move || {
            search_trace::scoped(worker_trace.as_ref(), || {
                provider.search_for(&query, &worker_titles, || worker.progress(0))
            })
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        statistics::record(
            &job.scope,
            job.statistics_id,
            provider.source(),
            Operation::Search,
            if !job.progress(0) {
                Outcome::Canceled
            } else {
                match &results {
                    Ok(rows) if rows.is_empty() => Outcome::NoMatch,
                    Ok(_) => Outcome::Success,
                    Err(error) => Outcome::music(*error),
                }
            },
            started,
        );
        let mut results = match results {
            Ok(results) => results,
            Err(MusicError::ProviderAuthenticationRequired) => {
                authentication_required = true;
                continue;
            }
            Err(MusicError::YtDlpMissing) => {
                last_error = AudioError::ExternalYtDlpMissing;
                continue;
            }
            Err(_) => continue,
        };
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        observed.retain_new(&mut results);
        plan.sort_candidates(&mut results);
        if let Some(trace) = &trace {
            for candidate in &results {
                trace.record("metadata_match", plan.trace_fields(candidate));
            }
        }
        let mismatches = results
            .iter()
            .filter(|candidate| plan.reviewable(candidate))
            .cloned()
            .collect::<Vec<_>>();
        if !mismatches.is_empty() {
            review_found |= crate::downloads::local_file::review::remember(
                auth,
                &target.scope,
                Some(target.recording),
                target.discovery_id.as_deref(),
                target.duration_ms,
                &mismatches,
            )
            .await
            .unwrap_or(0)
                > 0;
        }
        let candidates = results
            .into_iter()
            .filter(|candidate| plan.matches(candidate))
            .filter(|candidate| new_source(&mut seen, candidate))
            .take(CANDIDATES_PER_QUERY)
            .map(|candidate| ResolvedSource {
                recording: target.recording,
                title: target.title.clone(),
                artist: Some(target.artist.clone()),
                duration_ms: Some(target.duration_ms),
                source: SourceInput {
                    provider: candidate.provider,
                    external_key: candidate.external_id,
                },
                scope: target.scope.clone(),
                registered: false,
            })
            .collect::<Vec<_>>();
        if let Some(trace) = &trace {
            trace.record(
                "catalog_download_candidates_selected",
                serde_json::json!({
                    "provider": provider,
                    "sources": candidates.iter().map(|item| serde_json::json!({
                        "provider": item.source.provider, "external_id": item.source.external_key,
                    })).collect::<Vec<_>>(),
                }),
            );
        }
        if candidates.is_empty() {
            continue;
        }
        match download(auth, job, candidates, false).await {
            Ok(()) => {
                plan.trace_skipped(
                    trace.as_ref(),
                    &policy,
                    &attempted,
                    SkipReason::SourceSelected,
                );
                return Ok(());
            }
            Err(error) if retry_source(error) => {
                authentication_required |=
                    error == AudioError::ExternalProviderAuthenticationRequired;
                if error == AudioError::DownloadIdentityMismatch {
                    review_found = true;
                }
                last_error = error;
            }
            Err(error) => return Err(error),
        }
    }
    if !job.progress(0) {
        return Err(AudioError::DownloadCanceled);
    }
    let error = if authentication_required {
        AudioError::ExternalProviderAuthenticationRequired
    } else if last_error == AudioError::DownloadIdentityMismatch {
        AudioError::DownloadIdentityMismatch
    } else if review_found {
        AudioError::DownloadSourceReviewRequired
    } else {
        last_error
    };
    if let Some(trace) = &trace {
        trace.record(
            "catalog_download_resolution_exhausted",
            serde_json::json!({"error": error}),
        );
    }
    Err(error)
}

pub(super) async fn download(
    auth: &AuthClient,
    job: &Arc<Job>,
    sources: Vec<ResolvedSource>,
    manual: bool,
) -> Result<(), AudioError> {
    let mut last_error = AudioError::ExternalSourceMissing;
    let mut duration_mismatch = false;
    let mut authentication_required = false;
    for resolved in sources {
        if resolved.scope != job.scope {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let started = std::time::Instant::now();
        let record = |outcome| {
            statistics::record(
                &job.scope,
                job.statistics_id,
                resolved.source.provider,
                Operation::Download,
                outcome,
                started,
            )
        };
        let trace = source_trace(&resolved);
        if let Some(trace) = &trace {
            trace.record("catalog_download_source_attempt", serde_json::json!({
                "provider": resolved.source.provider, "external_id": resolved.source.external_key,
                "registered": resolved.registered, "ignore_duration": job.ignore_duration,
            }));
        }
        let (directory, expected) = {
            let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
            if profile.device != job.scope.device {
                return Err(AudioError::AudioProfileUnavailable);
            }
            if job.upgrade.is_none() {
                if let Some((asset, _)) = profile.verified_managed(resolved.recording).await? {
                    if !job.progress(asset.size_bytes as u64) {
                        return Err(AudioError::DownloadCanceled);
                    }
                    job.advance(Phase::Committing)?;
                    return Ok(());
                }
            }
            let observed = profile
                .observed_duration(resolved.source.provider, &resolved.source.external_key)
                .await?;
            let expected = expected_duration(resolved.duration_ms, observed);
            if expected.is_none() && !job.ignore_duration {
                eprintln!("meowwave: download rejected: no valid duration for source");
                if let Some(trace) = &trace {
                    trace.record("download_rejected", serde_json::json!({"reason": "missing_valid_expected_duration", "observed_ms": observed}));
                }
                record(Outcome::Mismatch);
                last_error = AudioError::DownloadIdentityMismatch;
                continue;
            }
            let expected = if job.ignore_duration { None } else { expected };
            (profile.managed_directory()?, expected)
        };
        if !crate::music::provider_policy::effective(auth, &job.scope, SourceOperation::Download)
            .await
            .enabled(resolved.source.provider)
        {
            record(Outcome::Disabled);
            continue;
        }
        std::fs::create_dir_all(&directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        job.attempt(
            Phase::Downloading,
            Some(DownloadAttempt::Provider {
                provider: resolved.source.provider.definition().id,
            }),
        )?;
        if !job.progress(0) {
            record(Outcome::Canceled);
            return Err(AudioError::DownloadCanceled);
        }
        let worker = job.clone();
        let source = resolved.source.clone();
        let provider = source.provider;
        let title_hint = resolved.title.clone();
        let worker_trace = trace.clone();
        let prepared = tauri::async_runtime::spawn_blocking(move || {
            search_trace::scoped(worker_trace.as_ref(), || {
                source.provider.prepare_download(
                    &source.external_key,
                    &title_hint,
                    &directory,
                    |bytes| worker.transfer_progress(bytes),
                )
            })
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        if let Err(error) = job.advance(Phase::Verifying) {
            record(if error == AudioError::DownloadCanceled {
                Outcome::Canceled
            } else {
                Outcome::LocalFailure
            });
            return Err(error);
        }
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                record(Outcome::music(error));
                eprintln!("meowwave: {} download failed: {error:?}", provider.as_str());
                authentication_required |= error == MusicError::ProviderAuthenticationRequired;
                last_error = match error {
                    MusicError::ProviderAuthenticationRequired => {
                        AudioError::ExternalProviderAuthenticationRequired
                    }
                    MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
                    MusicError::YtDlpMissing => AudioError::ExternalYtDlpMissing,
                    _ => AudioError::ExternalAudioUnavailable,
                };
                continue;
            }
        };
        let path = prepared.path.clone();
        let actual =
            tauri::async_runtime::spawn_blocking(inspect_download_task(path, trace.as_ref()))
                .await
                .map_err(|_| AudioError::AudioFormatUnsupported)?;
        let validation = actual.and_then(|actual| validate_duration(actual, expected));
        if let Some(trace) = &trace {
            trace.record("download_audio_verification", serde_json::json!({
                "provider": provider, "external_id": resolved.source.external_key,
                "expected_ms": expected, "actual_ms": actual.as_ref().ok(), "error": validation.as_ref().err(),
            }));
        }
        let duration = match validation {
            Ok(duration) => duration,
            Err(error) => {
                record(if error == AudioError::DownloadIdentityMismatch {
                    Outcome::Mismatch
                } else {
                    Outcome::Unsupported
                });
                duration_mismatch |= error == AudioError::DownloadIdentityMismatch;
                if let (Ok(actual), Some(expected)) = (actual, resolved.duration_ms) {
                    let candidate = crate::music::ExternalTrack {
                        provider,
                        external_id: resolved.source.external_key.clone(),
                        title: resolved.title.clone(),
                        channel: resolved.artist.clone(),
                        artists: Vec::new(),
                        duration_ms: u64::try_from(actual).ok(),
                    };
                    let _ = crate::downloads::local_file::review::remember(
                        auth,
                        &resolved.scope,
                        Some(resolved.recording),
                        None,
                        expected,
                        &[candidate],
                    )
                    .await;
                }
                last_error = error;
                continue;
            }
        };
        let measured = match upgrade::compare(job, &prepared.path).await {
            Ok(measured) => measured,
            Err(error) => {
                record(Outcome::NoMatch);
                if let Some(trace) = &trace {
                    trace.record(
                        "download_quality_rejected",
                        serde_json::json!({"error":error}),
                    );
                }
                last_error = error;
                continue;
            }
        };
        let metadata = Metadata::prepare(
            auth,
            &job.scope,
            resolved.recording,
            resolved.artist.as_deref(),
            &prepared.path,
        )
        .await;
        let remembered = crate::library::catalog::verified_sources::remember(
            auth,
            &resolved,
            u64::try_from(duration).ok(),
        )
        .await
        .is_ok();
        let registered = resolved.registered
            || (remembered
                && crate::library::catalog::verified_sources::publish(auth, &resolved)
                    .await
                    .is_ok());
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        job.check_commit_budget(&mut profile, &prepared.path)
            .await?;
        job.advance(Phase::Committing)?;
        let committed = profile
            .commit_managed(
                job.upgrade
                    .as_ref()
                    .map_or(resolved.recording, |target| target.recording),
                resolved.title.clone(),
                &prepared.path,
                duration,
                &metadata,
                CommitOrigin {
                    local_import: None,
                    upgrade: job.upgrade.clone(),
                    source_report: registered.then_some(resolved.source.clone()),
                    provenance: AudioProvenance::new(
                        if manual {
                            Delivery::Manual
                        } else {
                            Delivery::Direct
                        },
                        AudioOrigin::descriptor(
                            resolved.source.provider,
                            &resolved.source.external_key,
                            if manual {
                                Method::ManualSelection
                            } else {
                                Method::ProviderDownload
                            },
                            None,
                        ),
                    )
                    .with_measured_audio(measured),
                },
            )
            .await;
        record(match &committed {
            Ok(_) => Outcome::Success,
            Err(AudioError::DownloadCanceled) => Outcome::Canceled,
            Err(_) => Outcome::LocalFailure,
        });
        committed?;
        if let Some(trace) = &trace {
            trace.record(
                "catalog_download_committed",
                serde_json::json!({"duration_ms": duration}),
            );
        }
        return Ok(());
    }
    Err(if authentication_required {
        AudioError::ExternalProviderAuthenticationRequired
    } else if duration_mismatch {
        AudioError::DownloadIdentityMismatch
    } else {
        last_error
    })
}
