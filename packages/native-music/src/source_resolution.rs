//! Resolve a stable provider descriptor without preparing or retaining audio.
use std::collections::HashSet;

use crate::{search_trace, ExternalTrack, MusicSearchProvider};

mod plan;
pub use plan::{
    descriptor_provider, new_source, search_query, ObservedCandidates, SearchPlan, SearchPolicy,
    CANDIDATES_PER_QUERY, STORAGE_DESCRIPTOR_LIMIT,
};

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
    let plan = SearchPlan::new(artist, title, duration_ms, [], None, SearchPolicy::Prefetch);
    find_source_with_plan(&plan, current)
}

pub fn find_source_with_plan(
    plan: &SearchPlan,
    current: impl Fn() -> bool,
) -> Option<ExternalTrack> {
    let titles = plan.titles();
    resolve(
        plan,
        &current,
        |provider, query| {
            provider
                .search_for(query, &titles, &current)
                .unwrap_or_default()
        },
        |candidate| candidate.provider.probe(&candidate.external_id).is_ok(),
    )
}

fn resolve(
    plan: &SearchPlan,
    current: &impl Fn() -> bool,
    mut search: impl FnMut(MusicSearchProvider, &str) -> Vec<ExternalTrack>,
    mut probe: impl FnMut(&ExternalTrack) -> bool,
) -> Option<ExternalTrack> {
    if !plan.valid_target() {
        return None;
    }
    let mut seen = HashSet::new();
    let mut observed = ObservedCandidates::default();
    for (provider, query) in plan.queries() {
        if !current() {
            return None;
        }
        let mut candidates = search(*provider, query);
        if !current() {
            return None;
        }
        observed.retain_new(&mut candidates);
        plan.sort_candidates(&mut candidates);
        let mut selected = 0;
        for candidate in candidates {
            if !current() {
                return None;
            }
            let matched = plan.matches(&candidate);
            search_trace::event("metadata_match", || plan.trace_fields(&candidate));
            if !matched {
                continue;
            }
            let reason = if selected >= CANDIDATES_PER_QUERY {
                Some("provider_candidate_limit")
            } else if !new_source(&mut seen, &candidate) {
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

    #[test]
    fn configured_disabled_sources_never_reach_the_search_adapter() {
        use crate::provider_registry::policy::ProviderPolicy;
        let plan = || SearchPlan::new("Artist", "Song", 180_000, [], None, SearchPolicy::Playback);
        assert_eq!(
            plan().queries(),
            plan()
                .with_provider_policy(&ProviderPolicy::default())
                .queries()
        );
        let policy: ProviderPolicy = serde_json::from_str(
            r#"{"soundcloud":{"enabled":false},"youtube":{"priority":1},"hitmos_fm":{"enabled":false},"bandcamp":{"enabled":false},"netease":{"enabled":false},"khinsider":{"enabled":false}}"#,
        ).unwrap();
        let plan = plan().with_provider_policy(&policy);
        let mut seen = Vec::new();
        assert!(resolve(
            &plan,
            &|| true,
            |provider, _| {
                seen.push(provider);
                Vec::new()
            },
            |_| panic!("no candidate should be probed")
        )
        .is_none());
        assert!(!seen.is_empty());
        assert!(seen
            .iter()
            .all(|provider| provider.source() == MusicProvider::Youtube));
    }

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
            &SearchPlan::new("Artist", "Song", 180_000, [], None, SearchPolicy::Prefetch),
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
            &SearchPlan::new(
                "9Lana",
                "propose",
                234_000,
                [],
                None,
                SearchPolicy::Prefetch,
            ),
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
            &SearchPlan::new("Artist", "Song", 180_000, [], None, SearchPolicy::Prefetch),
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
