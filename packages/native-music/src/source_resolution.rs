//! Resolve a stable provider descriptor without preparing or retaining audio.
use std::collections::HashSet;

use crate::{matching::matches_track, search_trace, ExternalTrack, MusicSearchProvider};

/// One bounded, title-focused retry after the ordinary provider chain.
pub fn focused_query(artist: &str, title: &str) -> String {
    let title: String = title
        .chars()
        .filter(|ch| *ch != '"' && !ch.is_control())
        .take(160)
        .collect();
    let artist: String = artist
        .chars()
        .filter(|ch| !ch.is_control() && *ch != '"')
        .take(197 - title.chars().count())
        .collect();
    format!("{artist} \"{title}\"")
}

/// A video-specific retry, only after the usual provider searches fail.
pub fn video_query(artist: &str, title: &str) -> String {
    let focused = focused_query(artist, title);
    let prefix: String = focused.chars().take(197).collect();
    format!("{prefix} MV")
}

pub fn find_source(
    artist: &str,
    title: &str,
    duration_ms: u64,
    current: impl Fn() -> bool,
) -> Option<ExternalTrack> {
    resolve(
        artist,
        title,
        duration_ms,
        &current,
        |provider, query| {
            provider
                .search_for(query, &[title.to_owned()], &current)
                .unwrap_or_default()
        },
        |candidate| candidate.provider.probe(&candidate.external_id).is_ok(),
    )
}

fn resolve(
    artist: &str,
    title: &str,
    duration_ms: u64,
    current: &impl Fn() -> bool,
    mut search: impl FnMut(MusicSearchProvider, &str) -> Vec<ExternalTrack>,
    mut probe: impl FnMut(&ExternalTrack) -> bool,
) -> Option<ExternalTrack> {
    let query: String = format!("{artist} {title}")
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect();
    if query.trim().is_empty() || !(1..=1_200_000).contains(&duration_ms) {
        return None;
    }
    let mut seen = HashSet::new();
    let focused = focused_query(artist, title);
    let video = video_query(artist, title);
    for (provider, query) in [
        (MusicSearchProvider::Soundcloud, &query),
        (MusicSearchProvider::YoutubeMusic, &query),
        (MusicSearchProvider::Youtube, &query),
        (MusicSearchProvider::Youtube, &focused),
        (MusicSearchProvider::Youtube, &video),
    ] {
        if !current() {
            return None;
        }
        let mut candidates = search(provider, query);
        candidates.sort_by_key(|candidate| {
            std::cmp::Reverse(crate::matching::source_rank(
                artist,
                title,
                duration_ms,
                candidate,
            ))
        });
        let mut selected = 0;
        for candidate in candidates {
            let matched = matches_track(artist, title, duration_ms, &candidate);
            search_trace::event("metadata_match", || {
                let mut identity = candidate.clone();
                identity.duration_ms = Some(duration_ms);
                crate::source_assessment::trace_fields(
                    artist,
                    title,
                    &candidate,
                    duration_ms,
                    matches_track(artist, title, duration_ms, &identity),
                    (!candidate.provider.valid_id(&candidate.external_id)).then_some("invalid_id"),
                    matched,
                )
            });
            if !matched {
                continue;
            }
            let reason = if selected >= 2 {
                Some("provider_candidate_limit")
            } else if !seen.insert((candidate.provider.as_str(), candidate.external_id.clone())) {
                Some("duplicate_source")
            } else {
                None
            };
            if let Some(reason) = reason {
                search_trace::event(
                    "candidate_skipped",
                    || serde_json::json!({"candidate": search_trace::candidate_fields(&candidate), "reason": reason}),
                );
                continue;
            }
            selected += 1;
            if !current() {
                return None;
            }
            if probe(&candidate) && current() {
                search_trace::event("resolution_selected", || {
                    search_trace::candidate_fields(&candidate)
                });
                return Some(candidate);
            }
        }
    }
    search_trace::event("resolution_exhausted", || serde_json::json!({}));
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MusicProvider;
    use std::cell::Cell;

    fn candidate(id: &str, title: &str) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Soundcloud,
            external_id: id.into(),
            title: title.into(),
            channel: None,
            artists: vec!["Artist".into()],
            duration_ms: Some(180_000),
        }
    }

    #[test]
    fn resolves_only_exact_available_sources_and_skips_duplicate_probes() {
        let probes = Cell::new(0);
        let source = resolve(
            "Artist",
            "Song",
            180_000,
            &|| true,
            |provider, _| {
                if provider == MusicSearchProvider::Soundcloud {
                    vec![
                        candidate("1", "Song (Remix)"),
                        candidate("2", "Song"),
                        candidate("2", "Song"),
                        candidate("3", "Song"),
                    ]
                } else {
                    Vec::new()
                }
            },
            |track| {
                probes.set(probes.get() + 1);
                track.external_id == "3"
            },
        )
        .unwrap();
        assert_eq!(source.external_id, "3");
        assert_eq!(probes.get(), 2);
    }

    #[test]
    fn resolves_performer_cover_from_youtube() {
        let source = resolve(
            "9Lana",
            "propose",
            234_000,
            &|| true,
            |provider, _| {
                if provider != MusicSearchProvider::Youtube {
                    return Vec::new();
                }
                let mut track = candidate("XPLkkdMFmco", "【MV】propose / 9Lana cover");
                track.provider = MusicProvider::Youtube;
                track.channel = Some("9Lana".into());
                track.artists.clear();
                track.duration_ms = Some(234_000);
                vec![track]
            },
            |track| track.external_id == "XPLkkdMFmco",
        )
        .unwrap();
        assert_eq!(source.external_id, "XPLkkdMFmco");
    }

    #[test]
    fn cancellation_during_probe_does_not_return_stale_source() {
        let current = Cell::new(true);
        assert!(resolve(
            "Artist",
            "Song",
            180_000,
            &|| current.get(),
            |_, _| vec![candidate("1", "Song")],
            |_| {
                current.set(false);
                true
            },
        )
        .is_none());
    }
}
