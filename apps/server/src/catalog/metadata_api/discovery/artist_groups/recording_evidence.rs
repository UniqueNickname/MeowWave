//! Role-aware corroboration scoped to observed recording IDs. Findings are
//! artist evidence only: a compilation or guest appearance is not an edition
//! equivalence and must not collapse distinct releases.
use std::collections::{BTreeMap, BTreeSet};

use super::candidate_key;

use crate::{
    catalog::{artist_evidence, search_key},
    metadata::deezer::{DiscoveryArtist, DiscoveryTrack},
};

pub(super) const LIMIT: usize = 18;

#[derive(Clone, Debug)]
pub(super) struct Recording {
    pub(super) track: DiscoveryTrack,
    pub(super) isrc: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Match {
    Separate,
    Conflict,
    Credits { recordings: u8 },
    Identifiers { recordings: u8 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Role {
    Primary,
    Collaborator,
}

fn credit<'a>(track: &'a DiscoveryTrack, owner: &DiscoveryArtist) -> Option<(Role, Vec<&'a str>)> {
    let mut names = BTreeMap::new();
    let mut seen_owner = false;
    for artist in std::iter::once(&track.artist).chain(track.contributors.iter().flatten()) {
        if artist.id == owner.id {
            seen_owner = true;
        } else {
            // The same spelling credited under two different artist IDs in
            // one recording is not safe evidence of which performer it is.
            let key = search_key(&artist.name);
            if key.is_empty()
                || candidate_key(&artist.name) == candidate_key(&owner.name)
                || names
                    .insert(key, artist.id.as_str())
                    .is_some_and(|previous| previous != artist.id)
            {
                return None;
            }
        }
    }
    let role = if track.artist.id == owner.id {
        Role::Primary
    } else {
        Role::Collaborator
    };
    seen_owner.then(|| (role, names.into_values().collect()))
}

pub(super) fn credited(track: &DiscoveryTrack, owner: &DiscoveryArtist) -> bool {
    credit(track, owner).is_some()
}

fn co_credit_names(track: &DiscoveryTrack, ids: &[&str]) -> Vec<String> {
    std::iter::once(&track.artist)
        .chain(track.contributors.iter().flatten())
        .filter(|artist| ids.contains(&artist.id.as_str()))
        .map(|artist| search_key(&artist.name))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn isrc(recording: &Recording) -> Option<&str> {
    recording
        .isrc
        .as_deref()
        .filter(|id| artist_evidence::valid_isrc(id))
}

pub(super) fn exact_pair(
    left: &DiscoveryArtist,
    right: &DiscoveryArtist,
    a: &Recording,
    b: &Recording,
) -> bool {
    let label = artist_evidence::version_label(&a.track.title);
    !label.is_empty()
        && label == artist_evidence::version_label(&b.track.title)
        && a.track.duration_ms > 0
        && b.track.duration_ms > 0
        && a.track.duration_ms.abs_diff(b.track.duration_ms) <= 2500
        && a.track.contributors.is_some()
        && b.track.contributors.is_some()
        && isrc(a).zip(isrc(b)).is_some_and(|(a, b)| a == b)
        && credit(&a.track, left)
            .zip(credit(&b.track, right))
            .is_some_and(|((role_a, co_a), (role_b, co_b))| {
                role_a == role_b
                    && co_credit_names(&a.track, &co_a) == co_credit_names(&b.track, &co_b)
            })
}

pub(super) fn compare(
    left: &DiscoveryArtist,
    right: &DiscoveryArtist,
    a: &[Recording],
    b: &[Recording],
) -> Match {
    let mut recordings = BTreeMap::<String, (Vec<String>, bool)>::new();
    let mut hard_conflict = false;
    for x in a.iter().take(LIMIT) {
        let title = artist_evidence::version_label(&x.track.title);
        if title.is_empty() || x.track.duration_ms == 0 || x.track.contributors.is_none() {
            continue;
        }
        let Some((role, co_credits)) = credit(&x.track, left) else {
            continue;
        };
        let others = co_credit_names(&x.track, &co_credits);
        let mut compatible = Vec::new();
        for y in b.iter().take(LIMIT) {
            if artist_evidence::version_label(&y.track.title) != title
                || y.track.duration_ms == 0
                || y.track.contributors.is_none()
                || x.track.duration_ms.abs_diff(y.track.duration_ms) > 2500
            {
                continue;
            }
            let Some((peer_role, peer_credits)) = credit(&y.track, right) else {
                continue;
            };
            if role != peer_role || others != co_credit_names(&y.track, &peer_credits) {
                continue;
            }
            let codes = isrc(x).zip(isrc(y));
            if codes.is_some_and(|(l, r)| l != r) {
                hard_conflict = true;
                continue;
            }
            compatible.push((y.track.id.as_str(), codes.is_some()));
        }
        compatible.sort_unstable();
        compatible.dedup();
        if compatible.len() == 1 {
            // Reissues with the same title are one vote, even across albums.
            // More than one version on the opposite page is never guessed.
            recordings
                .entry(title)
                .and_modify(|vote| vote.1 &= compatible[0].1)
                .or_insert((others, compatible[0].1));
        }
    }
    if hard_conflict {
        return Match::Conflict;
    }
    let count = recordings.len() as u8;
    if count < 2 {
        return Match::Separate;
    }
    let verified = recordings.values().filter(|(_, exact)| *exact).count();
    if verified >= 2 {
        return Match::Identifiers { recordings: count };
    }
    let contexts: BTreeSet<_> = recordings.values().map(|(artists, _)| artists).collect();
    if contexts.len() >= 2 {
        return Match::Credits { recordings: count };
    }
    Match::Separate
}

#[cfg(test)]
mod tests;
