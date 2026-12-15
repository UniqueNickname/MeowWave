use std::collections::{HashSet, VecDeque};

use meowwave_native_music::{matching::matches_track, search_trace};
use tauri::{AppHandle, Manager};

use super::catalog_playback::emit_phase;

use super::{
    open_provider_audio, AudioError, AudioService, AudioSnapshot, AuthClient, PlaybackLaunch,
};
use crate::auth::catalog::external::{PlaybackSearch, ResolvedSource, SourceInput};
use crate::music::{search_music, ExternalTrack, MusicSearchProvider};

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
    let query = search_query(&target.artist, &target.title);
    let mut searches = VecDeque::new();
    let mut queried = HashSet::new();
    eprintln!("meowwave: playback: searching providers after saved sources failed");
    for provider in [
        MusicSearchProvider::Soundcloud,
        MusicSearchProvider::YoutubeMusic,
        MusicSearchProvider::Youtube,
    ] {
        searches.push_back((provider, query.clone(), None));
    }
    searches.push_back((
        MusicSearchProvider::Youtube,
        meowwave_native_music::source_resolution::focused_query(&target.artist, &target.title),
        None,
    ));
    searches.push_back((
        MusicSearchProvider::Youtube,
        meowwave_native_music::source_resolution::video_query(&target.artist, &target.title),
        None,
    ));
    let aliases = crate::auth::catalog::metadata::playback_aliases(auth, &target)
        .await
        .unwrap_or_default();
    let mut titles = vec![target.title.clone()];
    titles.extend(aliases.iter().map(|alias| alias.title.clone()));
    for alias in aliases.iter().take(2) {
        for provider in [
            MusicSearchProvider::YoutubeMusic,
            MusicSearchProvider::Youtube,
        ] {
            searches.push_back((
                provider,
                search_query(&alias.artist, &alias.title),
                Some((alias.artist.clone(), alias.title.clone())),
            ));
        }
    }
    if let Some(query) = aliases.iter().find_map(|alias| alias.album_query()) {
        searches.push_back((MusicSearchProvider::YoutubeMusic, query.clone(), None));
        searches.push_back((MusicSearchProvider::Youtube, query, None));
    }
    let mut observed = HashSet::new();
    let mut previews = Vec::new();
    while let Some((provider, query, alias)) = searches.pop_front() {
        // Identical query/provider pairs must not start another extractor.
        if !queried.insert((format!("{provider:?}"), query.to_lowercase())) {
            continue;
        }
        let matches = |candidate: &ExternalTrack| {
            meowwave_native_music::matching::candidate_versions_compatible(
                &target.artist,
                &target.title,
                candidate,
            ) && (playback_match(&target, candidate)
                    || aliases.iter().any(|alias| {
                        matches_track(&alias.artist, &alias.title, target.duration_ms, candidate)
                    }))
        };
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
        )
        .await
        {
            Ok(results) => results,
            Err(error) => {
                if error == crate::music::MusicError::ProviderAuthenticationRequired {
                    last_error = AudioError::ExternalProviderAuthenticationRequired;
                }
                eprintln!("meowwave: playback: provider {provider:?} search failed: {error:?}");
                continue;
            }
        };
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
        if let Some(trace) = &trace {
            for candidate in &results {
                let mut identity = candidate.clone();
                identity.duration_ms = Some(target.duration_ms);
                trace.record(
                    "metadata_match",
                    meowwave_native_music::source_assessment::trace_fields(
                        &target.artist,
                        &target.title,
                        candidate,
                        target.duration_ms,
                        matches(&identity),
                        None,
                        matches(candidate),
                    ),
                );
            }
        }
        results.sort_by_key(|candidate| {
            let (artist, title) = alias.as_ref().map_or(
                (target.artist.as_str(), target.title.as_str()),
                |(artist, title)| (artist.as_str(), title.as_str()),
            );
            std::cmp::Reverse(meowwave_native_music::matching::source_rank(
                artist,
                title,
                target.duration_ms,
                candidate,
            ))
        });
        for candidate in &results {
            if matches(candidate)
                || !meowwave_native_music::source_assessment::review_versions_compatible(
                    &target.title,
                    &candidate.title,
                )
            {
                continue;
            }
            let score = std::iter::once((target.artist.as_str(), target.title.as_str()))
                .chain(
                    aliases
                        .iter()
                        .map(|alias| (alias.artist.as_str(), alias.title.as_str())),
                )
                .filter_map(|(artist, title)| {
                    meowwave_native_music::source_assessment::preview_score(
                        artist,
                        title,
                        target.duration_ms,
                        candidate,
                    )
                })
                .max();
            if let Some(score) = score {
                previews.push((score, candidate.clone()));
            }
        }
        let matched = results
            .iter()
            .filter(|candidate| matches(candidate))
            .count();
        eprintln!(
            "meowwave: playback: provider {provider:?} candidates={} matched={matched}",
            results.len()
        );
        let candidates = results
            .into_iter()
            .filter(matches)
            .filter(|candidate| {
                seen.insert((candidate.provider.as_str(), candidate.external_id.clone()))
            })
            .take(2);
        for candidate in candidates {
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
        .filter(|(_, candidate)| {
            seen.insert((candidate.provider.as_str(), candidate.external_id.clone()))
        })
        .take(3)
    {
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

fn search_query(artist: &str, title: &str) -> String {
    format!("{artist} {title}")
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect()
}

fn playback_match(target: &PlaybackSearch, candidate: &ExternalTrack) -> bool {
    matches_track(&target.artist, &target.title, target.duration_ms, candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth::catalog::external::ProfileScope, music::MusicProvider};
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
