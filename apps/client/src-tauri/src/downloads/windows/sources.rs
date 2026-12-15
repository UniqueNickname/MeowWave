use meowwave_native_music::search_trace::{self, SearchTrace};

use super::*;
use crate::{
    auth::catalog::external::{PlaybackSearch, ResolvedSource, SourceInput},
    music::{MusicError, MusicSearchProvider},
};

pub(super) async fn acquire(
    auth: &AuthClient,
    job: &Arc<Job>,
    sources: Vec<ResolvedSource>,
    search: Option<PlaybackSearch>,
) -> Result<(), AudioError> {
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
    let mut last_error = match download(auth, job, sources).await {
        Ok(()) => return Ok(()),
        Err(error) if retry_source(error) => error,
        Err(error) => return Err(error),
    };
    review_found |= last_error == AudioError::DownloadSourceReviewRequired;
    let Some(target) = search else {
        return Err(last_error);
    };
    let query: String = format!("{} {}", target.artist, target.title)
        .chars()
        .filter(|ch| !ch.is_control())
        .take(200)
        .collect();
    let focused =
        meowwave_native_music::source_resolution::focused_query(&target.artist, &target.title);
    let aliases = crate::auth::catalog::metadata::playback_aliases(auth, &target)
        .await
        .unwrap_or_default();
    let mut identities = vec![(target.artist.clone(), target.title.clone())];
    identities.extend(
        aliases
            .iter()
            .map(|alias| (alias.artist.clone(), alias.title.clone())),
    );
    let titles = identities
        .iter()
        .map(|(_, title)| title.clone())
        .collect::<Vec<_>>();
    let mut searches = std::collections::VecDeque::from([
        (MusicSearchProvider::Soundcloud, query.clone()),
        (MusicSearchProvider::YoutubeMusic, query.clone()),
        (MusicSearchProvider::Youtube, query),
        (MusicSearchProvider::Youtube, focused),
    ]);
    for (artist, title) in identities.iter().skip(1).take(2) {
        let focused = meowwave_native_music::source_resolution::focused_query(artist, title);
        searches.push_back((MusicSearchProvider::YoutubeMusic, focused.clone()));
        searches.push_back((MusicSearchProvider::Youtube, focused));
    }
    if let Some(query) = aliases.iter().find_map(|alias| alias.album_query()) {
        searches.push_back((MusicSearchProvider::YoutubeMusic, query.clone()));
        searches.push_back((MusicSearchProvider::Youtube, query));
    }
    let mut queried = std::collections::HashSet::new();
    let mut observed = std::collections::HashSet::new();
    let mut authentication_required =
        last_error == AudioError::ExternalProviderAuthenticationRequired;
    while let Some((provider, query)) = searches.pop_front() {
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        if !queried.insert((format!("{provider:?}"), query.to_lowercase())) {
            continue;
        }
        job.advance(Phase::Resolving)?;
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
        let mut results = match results {
            Ok(results) => results,
            Err(MusicError::ProviderAuthenticationRequired) => {
                authentication_required = true;
                continue;
            }
            Err(_) => continue,
        };
        // Re-evaluate only changed observations: hydration can add new credits.
        results.retain(|candidate| {
            observed.insert((
                candidate.provider.as_str(),
                candidate.external_id.clone(),
                candidate.title.clone(),
                candidate.channel.clone(),
                candidate.artists.clone(),
                candidate.duration_ms,
            ))
        });
        let evidence = |candidate: &crate::music::ExternalTrack| {
            identities
                .iter()
                .filter(|_| {
                    meowwave_native_music::matching::candidate_versions_compatible(
                        &target.artist,
                        &target.title,
                        candidate,
                    )
                })
                .map(|(artist, title)| {
                    let rank = meowwave_native_music::matching::source_rank(
                        artist,
                        title,
                        target.duration_ms,
                        candidate,
                    );
                    let assessment = meowwave_native_music::source_assessment::assess(
                        artist,
                        title,
                        target.duration_ms,
                        candidate,
                    );
                    (rank, assessment.score, artist.as_str(), title.as_str())
                })
                .max_by_key(|(rank, score, _, _)| (*rank, *score))
                .unwrap_or((0, 0, target.artist.as_str(), target.title.as_str()))
        };
        results.sort_by_key(|candidate| std::cmp::Reverse(evidence(candidate).0));
        if let Some(trace) = &trace {
            for candidate in &results {
                let (rank, _, artist, title) = evidence(candidate);
                trace.record(
                    "metadata_match",
                    meowwave_native_music::source_assessment::trace_fields(
                        artist,
                        title,
                        candidate,
                        target.duration_ms,
                        meowwave_native_music::matching::matches_identity(artist, title, candidate),
                        None,
                        rank > 0,
                    ),
                );
            }
        }
        let mismatches = results
            .iter()
            .filter(|candidate| {
                let (rank, _, artist, title) = evidence(candidate);
                rank == 0
                    && candidate.provider == crate::music::MusicProvider::Youtube
                    && meowwave_native_music::matching::candidate_versions_compatible(
                        &target.artist,
                        &target.title,
                        candidate,
                    )
                    && candidate.duration_ms.is_some_and(|actual| {
                        meowwave_native_music::source_assessment::reviewable_duration(
                            target.duration_ms,
                            actual,
                        )
                    })
                    && (meowwave_native_music::matching::matches_identity(artist, title, candidate)
                        || meowwave_native_music::source_assessment::requires_review(
                            artist,
                            title,
                            target.duration_ms,
                            candidate,
                        ))
            })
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
            .filter(|candidate| evidence(candidate).0 > 0)
            .filter(|candidate| {
                seen.insert((candidate.provider.as_str(), candidate.external_id.clone()))
            })
            .take(2)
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
        match download(auth, job, candidates).await {
            Ok(()) => return Ok(()),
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

fn retry_source(error: AudioError) -> bool {
    matches!(
        error,
        AudioError::ExternalSourceMissing
            | AudioError::ExternalAudioUnavailable
            | AudioError::ExternalProviderUnavailable
            | AudioError::ExternalProviderAuthenticationRequired
            | AudioError::DownloadIdentityMismatch
            | AudioError::DownloadSourceReviewRequired
            | AudioError::AudioFormatUnsupported
    )
}

fn source_trace(resolved: &ResolvedSource) -> Option<SearchTrace> {
    SearchTrace::new(
        &resolved.scope.path,
        &resolved.title,
        resolved.artist.as_deref().unwrap_or_default(),
        resolved.duration_ms,
    )
}

pub(super) async fn download(
    auth: &AuthClient,
    job: &Arc<Job>,
    sources: Vec<ResolvedSource>,
) -> Result<(), AudioError> {
    let mut last_error = AudioError::ExternalSourceMissing;
    let mut duration_mismatch = false;
    let mut authentication_required = false;
    for resolved in sources {
        if resolved.scope != job.scope {
            return Err(AudioError::AudioProfileUnavailable);
        }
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
            if let Some((asset, _)) = profile.verified_managed(resolved.recording).await? {
                if !job.progress(asset.size_bytes as u64) {
                    return Err(AudioError::DownloadCanceled);
                }
                job.advance(Phase::Committing)?;
                return Ok(());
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
                last_error = AudioError::DownloadIdentityMismatch;
                continue;
            }
            let expected = if job.ignore_duration { None } else { expected };
            (profile.managed_directory()?, expected)
        };
        std::fs::create_dir_all(&directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        job.advance(Phase::Downloading)?;
        if !job.progress(0) {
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
        job.advance(Phase::Verifying)?;
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                eprintln!("meowwave: {} download failed: {error:?}", provider.as_str());
                authentication_required |= error == MusicError::ProviderAuthenticationRequired;
                last_error = match error {
                    MusicError::ProviderAuthenticationRequired => {
                        AudioError::ExternalProviderAuthenticationRequired
                    }
                    MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
                    _ => AudioError::ExternalAudioUnavailable,
                };
                continue;
            }
        };
        let path = prepared.path.clone();
        let actual =
            tauri::async_runtime::spawn_blocking(move || inspect_with_duration(&path, None))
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
        let metadata = Metadata::prepare(
            auth,
            &job.scope,
            resolved.recording,
            resolved.artist.as_deref(),
            &prepared.path,
        )
        .await;
        let remembered = crate::auth::catalog::verified_sources::remember(
            auth,
            &resolved,
            u64::try_from(duration).ok(),
        )
        .await
        .is_ok();
        let registered = resolved.registered
            || (remembered
                && crate::auth::catalog::verified_sources::publish(auth, &resolved)
                    .await
                    .is_ok());
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        job.check_commit_budget(&mut profile, &prepared.path)
            .await?;
        job.advance(Phase::Committing)?;
        profile
            .commit_managed(
                resolved.recording,
                resolved.title.clone(),
                &prepared.path,
                duration,
                &metadata,
                registered.then_some(resolved.source.clone()),
            )
            .await?;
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
