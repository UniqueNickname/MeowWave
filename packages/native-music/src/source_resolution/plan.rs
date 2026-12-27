//! Shared query planning and identity evidence, without application state or I/O.
use std::{cmp::Reverse, collections::HashSet};

use crate::{matching, source_assessment, ExternalTrack, MusicProvider, MusicSearchProvider};

use super::{focused_query, video_query};
use crate::provider_registry::{
    central::SourceOperation,
    policy::{ProviderPolicy, SkipReason},
};

pub const CANDIDATES_PER_QUERY: usize = 2;
pub const STORAGE_DESCRIPTOR_LIMIT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchPolicy {
    Playback,
    Download,
    Prefetch,
}

/// Storage only accepts valid descriptors from supported download adapters.
pub fn descriptor_provider(provider: &str, key: &str) -> Option<MusicProvider> {
    MusicProvider::from_name(provider).filter(|provider| {
        use crate::provider_registry::{Capability, Platform};
        provider.valid_id(key)
            && provider
                .definition()
                .supports(Platform::Storage, Capability::Download)
    })
}

/// A worker needs canonical artist, title and duration before admitting a new descriptor.
pub fn storage_search_plan(
    artist: &str,
    title: &str,
    duration_ms: u64,
    aliases: &[String],
) -> Option<SearchPlan> {
    if artist.trim().is_empty()
        || title.trim().is_empty()
        || !(1..=1_200_000).contains(&duration_ms)
    {
        return None;
    }
    Some(SearchPlan::new(
        artist,
        title,
        duration_ms,
        aliases
            .iter()
            .filter(|alias| !alias.trim().is_empty())
            .map(|alias| (alias.clone(), title.to_owned())),
        None,
        SearchPolicy::Download,
    ))
}

pub fn search_query(artist: &str, title: &str) -> String {
    format!("{artist} {title}")
        .chars()
        .filter(|character| !character.is_control())
        .take(200)
        .collect()
}

type Observation = (
    &'static str,
    String,
    String,
    Option<String>,
    Vec<String>,
    Option<u64>,
);

/// Hydration may add credits to a previously observed ID.
#[derive(Default)]
pub struct ObservedCandidates(HashSet<Observation>);

impl ObservedCandidates {
    pub fn retain_new(&mut self, candidates: &mut Vec<ExternalTrack>) {
        candidates.retain(|candidate| {
            self.0.insert((
                candidate.provider.as_str(),
                candidate.external_id.clone(),
                candidate.title.clone(),
                candidate.channel.clone(),
                candidate.artists.clone(),
                candidate.duration_ms,
            ))
        });
    }
}

pub fn new_source(seen: &mut HashSet<(&'static str, String)>, candidate: &ExternalTrack) -> bool {
    seen.insert((candidate.provider.as_str(), candidate.external_id.clone()))
}

pub struct SearchPlan {
    operation: SourceOperation,
    identities: Vec<(String, String)>,
    duration_ms: u64,
    queries: Vec<(MusicSearchProvider, String)>,
}

impl SearchPlan {
    pub fn new(
        artist: &str,
        title: &str,
        duration_ms: u64,
        aliases: impl IntoIterator<Item = (String, String)>,
        album_query: Option<String>,
        policy: SearchPolicy,
    ) -> Self {
        use MusicSearchProvider::{Youtube, YoutubeMusic};

        let mut identities = vec![(artist.to_owned(), title.to_owned())];
        identities.extend(aliases.into_iter().take(6));
        let query = search_query(artist, title);
        let mut queries: Vec<_> = crate::provider_registry::CATALOG_INITIAL_SEARCH
            .into_iter()
            .map(|provider| (provider, query.clone()))
            .collect();
        queries.push((Youtube, focused_query(artist, title)));
        queries.push((MusicSearchProvider::Bandcamp, query.clone()));
        queries.push((MusicSearchProvider::Netease, query.clone()));
        if policy == SearchPolicy::Download {
            queries.push((MusicSearchProvider::Monochrome, query.clone()));
            queries.push((MusicSearchProvider::Flacora, query.clone()));
        }
        if policy != SearchPolicy::Download {
            queries.push((Youtube, video_query(artist, title)));
        }
        for (artist, title) in identities.iter().skip(1).take(2) {
            let query = if policy == SearchPolicy::Download {
                focused_query(artist, title)
            } else {
                search_query(artist, title)
            };
            queries.push((YoutubeMusic, query.clone()));
            queries.push((Youtube, query));
        }
        if let Some(query) = album_query {
            let query: String = query
                .chars()
                .filter(|character| !character.is_control())
                .take(200)
                .collect();
            queries.push((MusicSearchProvider::Bandcamp, query.clone()));
            queries.push((YoutubeMusic, query.clone()));
            queries.push((Youtube, query));
        }
        let mut seen = HashSet::new();
        queries.retain(|(provider, query)| {
            !query.trim().is_empty() && seen.insert((format!("{provider:?}"), query.to_lowercase()))
        });
        Self {
            operation: match policy {
                SearchPolicy::Download => SourceOperation::Download,
                SearchPolicy::Playback | SearchPolicy::Prefetch => SourceOperation::Playback,
            },
            identities,
            duration_ms,
            queries,
        }
    }

    pub fn with_provider_policy(mut self, policy: &ProviderPolicy) -> Self {
        self.queries.retain(|(provider, _)| {
            policy
                .search_skip(provider.source(), self.operation)
                .is_none()
        });
        self.queries
            .sort_by_key(|(provider, _)| policy.priority(provider.source()));
        self
    }

    /// Select the next query with the policy at dispatch, not the policy
    /// that was available before earlier candidate attempts or metadata reads.
    pub fn next_permitted_query(
        &self,
        policy: &ProviderPolicy,
        attempted: &mut HashSet<usize>,
    ) -> Option<(MusicSearchProvider, String)> {
        if !self.valid_target() {
            return None;
        }
        let (index, query) = self
            .queries
            .iter()
            .enumerate()
            .filter(|(index, (provider, _))| {
                !attempted.contains(index)
                    && policy
                        .search_skip(provider.source(), self.operation)
                        .is_none()
            })
            .min_by_key(|(index, (provider, _))| (policy.priority(provider.source()), *index))?;
        attempted.insert(index);
        Some(query.clone())
    }

    /// Report each unqueried source once, including both YouTube surfaces under one ID.
    pub fn trace_skipped(
        &self,
        trace: Option<&crate::search_trace::SearchTrace>,
        policy: &ProviderPolicy,
        attempted: &HashSet<usize>,
        fallback: SkipReason,
    ) {
        let Some(trace) = trace else { return };
        for provider in crate::provider_registry::REGISTRY
            .iter()
            .filter_map(|p| p.source)
        {
            if attempted.iter().any(|&index| {
                self.queries
                    .get(index)
                    .is_some_and(|q| q.0.source() == provider)
            }) {
                continue;
            }
            let reason = if !self.valid_target() {
                SkipReason::InvalidTarget
            } else {
                policy
                    .search_skip(provider, self.operation)
                    .unwrap_or(fallback)
            };
            trace.record(
                "provider_search_skipped",
                serde_json::json!({
                    "provider": provider, "operation": self.operation, "reason": reason,
                }),
            );
        }
    }

    pub(super) fn valid_target(&self) -> bool {
        (1..=1_200_000).contains(&self.duration_ms)
            && !search_query(&self.identities[0].0, &self.identities[0].1)
                .trim()
                .is_empty()
    }

    pub fn queries(&self) -> &[(MusicSearchProvider, String)] {
        &self.queries
    }

    pub fn titles(&self) -> Vec<String> {
        self.identities
            .iter()
            .map(|(_, title)| title.clone())
            .collect()
    }

    fn canonical_version(&self, candidate: &ExternalTrack) -> bool {
        let (artist, title) = &self.identities[0];
        matching::candidate_versions_compatible(artist, title, candidate)
    }

    fn evidence(&self, candidate: &ExternalTrack) -> (u64, u8, &str, &str) {
        let (artist, title) = &self.identities[0];
        if !self.canonical_version(candidate) {
            return (0, 0, artist, title);
        }
        self.identities
            .iter()
            .map(|(artist, title)| {
                let rank = if crate::flacora::deferred_duration(candidate) {
                    u64::from(matching::matches_identity(artist, title, candidate))
                } else {
                    matching::source_rank(artist, title, self.duration_ms, candidate)
                };
                let assessment =
                    source_assessment::assess(artist, title, self.duration_ms, candidate);
                (rank, assessment.score, artist.as_str(), title.as_str())
            })
            .max_by_key(|(rank, score, _, _)| (*rank, *score))
            .unwrap_or((0, 0, artist, title))
    }

    pub fn rank(&self, candidate: &ExternalTrack) -> u64 {
        self.evidence(candidate).0
    }

    pub fn matches(&self, candidate: &ExternalTrack) -> bool {
        self.rank(candidate) > 0
    }

    pub fn sort_candidates(&self, candidates: &mut [ExternalTrack]) {
        candidates.sort_by_cached_key(|candidate| {
            let rank = self.rank(candidate);
            // Quality never admits a mismatched recording. Among admitted
            // Flacora candidates prefer FLAC and then the advertised quality.
            let quality = if rank > 0 && candidate.provider == MusicProvider::Flacora {
                crate::flacora::quality(&candidate.external_id)
            } else {
                0
            };
            Reverse((rank > 0, quality, rank))
        });
    }

    pub fn trace_fields(&self, candidate: &ExternalTrack) -> serde_json::Value {
        let (rank, _, artist, title) = self.evidence(candidate);
        source_assessment::trace_fields(
            artist,
            title,
            candidate,
            self.duration_ms,
            self.canonical_version(candidate)
                && self
                    .identities
                    .iter()
                    .any(|(artist, title)| matching::matches_identity(artist, title, candidate)),
            (!candidate.provider.valid_id(&candidate.external_id)).then_some("invalid_id"),
            rank > 0,
        )
    }

    /// Playback-only audition; never authorizes a persistent descriptor.
    pub fn preview_score(&self, candidate: &ExternalTrack) -> Option<(u8, Reverse<u64>)> {
        if matches!(
            candidate.provider,
            MusicProvider::Bandcamp | MusicProvider::Flacora | MusicProvider::Monochrome
        ) || self.matches(candidate)
            || !source_assessment::review_versions_compatible(
                &self.identities[0].1,
                &candidate.title,
            )
        {
            return None;
        }
        self.identities
            .iter()
            .filter_map(|(artist, title)| {
                source_assessment::preview_score(artist, title, self.duration_ms, candidate)
            })
            .max()
    }

    /// Download-only manual review; never bypasses canonical version checks.
    pub fn reviewable(&self, candidate: &ExternalTrack) -> bool {
        let (rank, _, artist, title) = self.evidence(candidate);
        rank == 0
            && candidate.provider == MusicProvider::Youtube
            && self.canonical_version(candidate)
            && candidate.duration_ms.is_some_and(|actual| {
                source_assessment::reviewable_duration(self.duration_ms, actual)
            })
            && (matching::matches_identity(artist, title, candidate)
                || source_assessment::requires_review(artist, title, self.duration_ms, candidate))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(policy: SearchPolicy) -> SearchPlan {
        SearchPlan::new(
            "ATLUS Sound Team",
            "Memories of the City (P3R ver.)",
            180_000,
            [("ATLUS Sound Team".into(), "街の記憶 (P3R ver.)".into())],
            None,
            policy,
        )
    }

    #[test]
    fn policies_share_strict_identity_and_rank() {
        for (title, duration, expected) in [
            ("街の記憶 (P3R ver.)", Some(180_000), true),
            ("街の記憶 (P3R ver.) (Live)", Some(180_000), false),
            ("街の記憶 (P3R ver.) (Remix)", Some(180_000), false),
            ("街の記憶 (P3R ver.) (Cover)", Some(180_000), false),
            ("街の記憶 (P3R ver.)", Some(30_000), false),
            ("街の記憶 (P3R ver.)", None, false),
        ] {
            let candidate = ExternalTrack {
                provider: MusicProvider::Youtube,
                external_id: "abcdefghijk".into(),
                title: title.into(),
                channel: None,
                artists: vec!["ATLUS Sound Team".into()],
                duration_ms: duration,
            };
            let baseline = plan(SearchPolicy::Playback).rank(&candidate);
            for policy in [
                SearchPolicy::Playback,
                SearchPolicy::Download,
                SearchPolicy::Prefetch,
            ] {
                let plan = plan(policy);
                assert_eq!(plan.matches(&candidate), expected, "{title}");
                assert_eq!(plan.rank(&candidate), baseline);
            }
        }
    }

    #[test]
    fn storage_plan_requires_canonical_identity_and_duration() {
        assert!(storage_search_plan("", "Synthetic Song", 180_000, &[]).is_none());
        assert!(storage_search_plan("Synthetic Artist", "", 180_000, &[]).is_none());
        assert!(storage_search_plan("Synthetic Artist", "Synthetic Song", 0, &[]).is_none());
        assert!(storage_search_plan("Synthetic Artist", "Synthetic Song", 180_000, &[]).is_some());
        assert_eq!(
            descriptor_provider("monochrome", &format!("x:{}", "a".repeat(43))),
            Some(MusicProvider::Monochrome)
        );
    }

    #[test]
    fn query_budget_is_bounded_and_deduplicated() {
        let aliases = (0..10).map(|_| ("Artist".into(), "Song".into()));
        let plan = SearchPlan::new(
            "Artist",
            "Song",
            180_000,
            aliases,
            Some("Artist Song".into()),
            SearchPolicy::Playback,
        );
        assert_eq!(plan.queries().len(), 8);
        assert_eq!(plan.titles().len(), 7);
    }

    #[test]
    fn in_flight_plan_respects_revocation_and_new_order_without_repeating_a_query() {
        let plan = plan(SearchPolicy::Download);
        let youtube_first: ProviderPolicy =
            serde_json::from_str(r#"{"youtube":{"priority":0},"soundcloud":{"priority":1},"hitmos_fm":{"enabled":false},"bandcamp":{"enabled":false},"netease":{"enabled":false},"flacora":{"enabled":false},"monochrome":{"enabled":false}}"#)
                .unwrap();
        let soundcloud_only: ProviderPolicy =
            serde_json::from_str(r#"{"youtube":{"enabled":false},"hitmos_fm":{"enabled":false},"bandcamp":{"enabled":false},"netease":{"enabled":false},"flacora":{"enabled":false},"monochrome":{"enabled":false}}"#)
                .unwrap();
        let mut attempted = HashSet::new();
        assert!(plan
            .next_permitted_query(&ProviderPolicy::unavailable(), &mut attempted)
            .is_none());
        let first = plan
            .next_permitted_query(&youtube_first, &mut attempted)
            .unwrap();
        assert_eq!(first.0.source(), MusicProvider::Youtube);
        let second = plan
            .next_permitted_query(&soundcloud_only, &mut attempted)
            .unwrap();
        assert_eq!(second.0.source(), MusicProvider::Soundcloud);
        assert!(plan
            .next_permitted_query(&soundcloud_only, &mut attempted)
            .is_none());
        let resumed = plan
            .next_permitted_query(&youtube_first, &mut attempted)
            .unwrap();
        assert_eq!(resumed.0.source(), MusicProvider::Youtube);
        assert_ne!(first, resumed);
    }

    #[test]
    fn observations_with_new_credits_are_not_discarded() {
        let mut observed = ObservedCandidates::default();
        let mut candidate = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: "Song".into(),
            channel: None,
            artists: Vec::new(),
            duration_ms: Some(180_000),
        };
        let mut results = vec![candidate.clone(), candidate.clone()];
        observed.retain_new(&mut results);
        assert_eq!(results.len(), 1);
        candidate.artists.push("Artist".into());
        results = vec![candidate];
        observed.retain_new(&mut results);
        assert_eq!(results.len(), 1);
    }
}
