use meowwave_native_music::provider_registry::policy::SkipReason;
use std::collections::HashSet;

use meowwave_native_music::{
    search_trace,
    source_resolution::{
        new_source, ObservedCandidates, SearchPlan, SearchPolicy, CANDIDATES_PER_QUERY,
    },
};
use tauri::{AppHandle, Manager};

use super::catalog_playback::emit_phase;

use super::{
    open_provider_audio, AudioError, AudioService, AudioSnapshot, AuthClient, PlaybackLaunch,
};
use crate::library::catalog::external::{PlaybackSearch, ResolvedSource, SourceInput};
use crate::music::search_music;

pub(super) async fn open_discovered(
    app: &AppHandle,
    service: &AudioService,
    auth: &AuthClient,
    target: PlaybackSearch,
    launch: PlaybackLaunch,
    mut last_error: AudioError,
    mut seen: HashSet<(&'static str, String)>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let generation = launch.generation;
    let trace_track = crate::music::search_trace::TraceTrack::new(
        &target.title,
        &target.artist,
        Some(target.duration_ms),
    );
    let trace = trace_track.trace(&target.scope);
    if let Some(trace) = &trace {
        trace.record("catalog_playback_search_started", serde_json::json!({}));
    }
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
        SearchPolicy::Playback,
    );
    let titles = plan.titles();
    let mut observed = ObservedCandidates::default();
    let mut previews = Vec::new();
    let epoch = service.playback_generation();
    let mut attempted = HashSet::new();
    loop {
        let policy = crate::music::provider_policy::effective(
            auth,
            &target.scope,
            meowwave_native_music::provider_registry::central::SourceOperation::Playback,
        )
        .await;
        let Some((provider, query)) = plan.next_permitted_query(&policy, &mut attempted) else {
            plan.trace_skipped(trace.as_ref(), &policy, &attempted, SkipReason::NotPlanned);
            break;
        };
        if *epoch.borrow() != generation {
            return Ok(None);
        }
        emit_phase(Some(app), generation, "searching");
        let mut results = match search_music(
            app.clone(),
            app.state(),
            app.state(),
            provider,
            query.clone(),
            None,
            Some(generation),
            Some(trace_track.clone()),
            Some(titles.clone()),
            None,
        )
        .await
        {
            Ok(results) => results,
            Err(error) => {
                last_error = match error {
                    crate::music::MusicError::ProviderAuthenticationRequired => {
                        AudioError::ExternalProviderAuthenticationRequired
                    }
                    crate::music::MusicError::YtDlpMissing => AudioError::ExternalYtDlpMissing,
                    _ => last_error,
                };
                eprintln!("meowwave: playback: provider {provider:?} search failed: {error:?}");
                continue;
            }
        };
        if *epoch.borrow() != generation {
            return Ok(None);
        }
        observed.retain_new(&mut results);
        if let Some(trace) = &trace {
            for candidate in &results {
                trace.record("metadata_match", plan.trace_fields(candidate));
            }
        }
        plan.sort_candidates(&mut results);
        for candidate in &results {
            if let Some(score) = plan.preview_score(candidate) {
                previews.push((score, candidate.clone()));
            }
        }
        let matched = results
            .iter()
            .filter(|candidate| plan.matches(candidate))
            .count();
        eprintln!(
            "meowwave: playback: provider {provider:?} candidates={} matched={matched}",
            results.len()
        );
        let candidates = results
            .into_iter()
            .filter(|candidate| plan.matches(candidate))
            .filter(|candidate| new_source(&mut seen, candidate))
            .take(CANDIDATES_PER_QUERY);
        for candidate in candidates {
            if *epoch.borrow() != generation {
                return Ok(None);
            }
            if let Some(trace) = &trace {
                trace.record(
                    "catalog_playback_candidate_attempt",
                    search_trace::candidate_fields(&candidate),
                );
            }
            let source = SourceInput {
                provider: candidate.provider,
                external_key: candidate.external_id,
            };
            let resolved = ResolvedSource {
                recording: target.recording,
                title: target.title.clone(),
                artist: Some(target.artist.clone()),
                duration_ms: Some(target.duration_ms),
                source,
                scope: target.scope.clone(),
                registered: false,
            };
            emit_phase(Some(app), generation, "opening");
            match open_provider_audio(
                service,
                auth,
                resolved.source.clone(),
                target.title.clone(),
                target.scope.clone(),
                Some(target.recording),
                launch,
            )
            .await
            {
                Ok(Some(snapshot)) if snapshot.error.is_some() => {
                    last_error = snapshot
                        .error
                        .unwrap_or(AudioError::ExternalAudioUnavailable);
                    if let Some(trace) = &trace {
                        trace.record(
                            "catalog_playback_candidate_failed",
                            serde_json::json!({"error": last_error}),
                        );
                    }
                }
                Err(
                    error @ (AudioError::ExternalAudioUnavailable
                    | AudioError::ExternalProviderUnavailable
                    | AudioError::ExternalYtDlpMissing
                    | AudioError::ExternalProviderAuthenticationRequired
                    | AudioError::AudioFormatUnsupported
                    | AudioError::AudioPlaybackFailed),
                ) => {
                    last_error = error;
                    if let Some(trace) = &trace {
                        trace.record(
                            "catalog_playback_candidate_failed",
                            serde_json::json!({"error": error}),
                        );
                    }
                }
                Ok(Some(snapshot)) => {
                    if let Some(trace) = &trace {
                        trace.record(
                            "catalog_playback_selected",
                            serde_json::json!({"duration_ms": snapshot.duration_ms}),
                        );
                    }
                    plan.trace_skipped(
                        trace.as_ref(),
                        &policy,
                        &attempted,
                        SkipReason::SourceSelected,
                    );
                    super::provider::remember_playable(
                        auth,
                        resolved,
                        snapshot.duration_ms,
                        Some(app),
                    )
                    .await;
                    return Ok(Some(snapshot));
                }
                result => return result,
            }
        }
    }
    // Strict candidates from every provider have priority. An audition is
    // deliberately not a source hint or a verified playback observation.
    previews.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    for (_, candidate) in previews
        .into_iter()
        .filter(|(_, candidate)| new_source(&mut seen, candidate))
        .take(3)
    {
        if *epoch.borrow() != generation {
            return Ok(None);
        }
        if let Some(trace) = &trace {
            trace.record(
                "catalog_playback_preview_attempt",
                search_trace::candidate_fields(&candidate),
            );
        }
        emit_phase(Some(app), generation, "opening");
        match super::provider::open_preview(
            service,
            auth,
            candidate,
            target.title.clone(),
            target.scope.clone(),
            launch,
            target.duration_ms,
        )
        .await
        {
            Ok(Some(snapshot)) if snapshot.error.is_some() => {
                last_error = snapshot
                    .error
                    .unwrap_or(AudioError::ExternalAudioUnavailable);
            }
            Err(
                error @ (AudioError::ExternalAudioUnavailable
                | AudioError::ExternalProviderUnavailable
                | AudioError::ExternalYtDlpMissing
                | AudioError::ExternalProviderAuthenticationRequired
                | AudioError::AudioFormatUnsupported
                | AudioError::AudioPlaybackFailed),
            ) => last_error = error,
            result => return result,
        }
    }
    if let Some(trace) = &trace {
        trace.record(
            "catalog_playback_search_exhausted",
            serde_json::json!({"error": last_error}),
        );
    }
    Err(last_error)
}

#[cfg(test)]
fn playback_match(target: &PlaybackSearch, candidate: &crate::music::ExternalTrack) -> bool {
    SearchPlan::new(
        &target.artist,
        &target.title,
        target.duration_ms,
        [],
        None,
        SearchPolicy::Playback,
    )
    .matches(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        library::local_profile::ProfileScope,
        music::{ExternalTrack, MusicProvider},
    };
    use uuid::Uuid;

    #[test]
    fn metadata_search_requires_the_same_artist_title_version_and_duration() {
        let target = PlaybackSearch {
            recording: Uuid::nil(),
            title: "Song".into(),
            artist: "Artist".into(),
            duration_ms: 100_000,
            discovery_id: None,
            scope: ProfileScope {
                path: "profile".into(),
                device: Uuid::nil(),
            },
        };
        let mut candidate = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: "Song".into(),
            channel: None,
            artists: vec!["Artist".into()],
            duration_ms: Some(100_000),
        };
        assert!(playback_match(&target, &candidate));
        candidate.title = "Song (Remix)".into();
        assert!(!playback_match(&target, &candidate));
        candidate.title = "Song (Cover)".into();
        assert!(!playback_match(&target, &candidate));
        candidate.title = "Song".into();
        candidate.duration_ms = None;
        assert!(!playback_match(&target, &candidate));
    }
}
