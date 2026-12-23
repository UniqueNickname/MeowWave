use super::*;
use crate::metadata::deezer::DiscoveryTrack;

mod spotify_credit;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct TrackChoice {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub release_type: Option<String>,
    pub duration_ms: u64,
    pub root: String,
    pub source: SourceId,
}

impl TrackChoice {
    pub fn from_track(
        track: DiscoveryTrack,
        root: &str,
        release: Option<&cache::ReleaseRef>,
    ) -> Option<Self> {
        let source = track_source(&track.id)?;
        let mut artists = vec![track.artist.name];
        for contributor in track.contributors.unwrap_or_default() {
            if !artists.contains(&contributor.name) {
                artists.push(contributor.name);
            }
        }
        Some(Self {
            id: track.id,
            title: track.title,
            artists,
            source,
            duration_ms: track.duration_ms,
            album: release
                .map(|r| r.title.clone())
                .or_else(|| track.album.as_ref().map(|a| a.title.clone())),
            release_type: release
                .and_then(|r| r.kind.clone())
                .or_else(|| track.album.and_then(|a| a.release_type)),
            root: root.into(),
        })
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TrackInput {
    pub title: String,
    pub artists: Vec<String>,
    pub duration_ms: Option<u64>,
    pub album: Option<String>,
}

fn name_matches(input: &TrackInput, candidate: &TrackChoice, index: &cache::Index) -> bool {
    if input.artists.is_empty() {
        return false;
    }
    let mut names: HashSet<_> = candidate.artists.iter().map(|s| name_key(s)).collect();
    // Accept a translated primary name only for a confirmed artist group,
    // never a co-credit by name similarity alone.
    if names.iter().any(|n| index.aliases.contains(n)) {
        names.extend(index.aliases.iter().cloned());
    }
    input
        .artists
        .iter()
        .all(|artist| names.contains(&name_key(artist)))
        && (candidate.artists.len() == input.artists.len()
            || candidate.artists.iter().all(|name| {
                input.artists.iter().any(|a| name_key(a) == name_key(name))
                    || index.aliases.contains(&name_key(name))
            }))
}

// An incomplete credit list is acceptable only when the omitted artist
// lookups completed without a profile. The track must be on a requested
// artist's verified index, with no unrelated credits or version mismatch.
fn partial_credit_match(
    input: &TrackInput,
    track: &TrackChoice,
    index: &cache::Index,
    unindexed: &HashSet<String>,
) -> bool {
    if unindexed.is_empty() || !exact_title(input, track) || track.artists.is_empty() {
        return false;
    }
    let requested: HashSet<_> = input.artists.iter().map(|name| name_key(name)).collect();
    let returned: HashSet<_> = track.artists.iter().map(|name| name_key(name)).collect();
    let alias_match = requested.iter().any(|name| index.aliases.contains(name))
        && returned.iter().any(|name| index.aliases.contains(name));
    let present =
        |name: &String| returned.contains(name) || (alias_match && index.aliases.contains(name));
    let expected =
        |name: &String| requested.contains(name) || (alias_match && index.aliases.contains(name));
    // Corroborate the exact title with the input's album or duration;
    // an unrelated namesake or genuinely distinct collaboration must not win.
    let corroborated = input.duration_ms.is_some()
        || input
            .album
            .as_ref()
            .zip(track.album.as_ref())
            .is_some_and(|(a, b)| name_key(a) == name_key(b));
    corroborated
        && requested
            .iter()
            .any(|name| !unindexed.contains(name) && present(name))
        && requested
            .iter()
            .all(|name| present(name) || unindexed.contains(name))
        && returned.iter().all(expected)
}

fn album_rank(kind: Option<&str>) -> u8 {
    match kind {
        Some("album") => 0,
        Some("ep") => 1,
        Some("single") => 2,
        _ => 3,
    }
}

fn exact_title(input: &TrackInput, track: &TrackChoice) -> bool {
    crate::catalog::artist_evidence::search_cards::label(&input.title)
        == crate::catalog::artist_evidence::search_cards::label(&track.title)
}

fn script(value: &str) -> (bool, bool) {
    (
        crate::catalog::artist_evidence::search_cards::japanese_or_chinese(value),
        value
            .chars()
            .any(|ch| matches!(ch, '\u{0400}'..='\u{052f}')),
    )
}

fn plausible(
    input: &TrackInput,
    track: &TrackChoice,
    index: &cache::Index,
    unindexed: &HashSet<String>,
    primary_only: bool,
) -> bool {
    let spotify_match = primary_only && spotify_credit::eligible(input, track, index);
    if !crate::catalog::artist_evidence::localized::compatible_import_versions(
        &input.title,
        input.album.as_deref(),
        &track.title,
        track.album.as_deref(),
    ) || !(name_matches(input, track, index)
        || partial_credit_match(input, track, index, unindexed)
        || spotify_match)
        || track.duration_ms == 0
        || input
            .duration_ms
            .is_some_and(|duration| duration.abs_diff(track.duration_ms) > 5000)
    {
        return false;
    }
    // A localized title may be a candidate only with sufficient corroboration.
    exact_title(input, track)
        || spotify_match
        || (input.duration_ms.is_some() && script(&input.title) != script(&track.title))
        || (input.duration_ms.is_some()
            && input
                .album
                .as_ref()
                .zip(track.album.as_ref())
                .is_some_and(|(a, b)| name_key(a) == name_key(b)))
}

pub(super) fn rank<'a>(
    input: &TrackInput,
    index: &'a cache::Index,
    order: &[SourceId],
    prefer_file_edition: bool,
    unindexed: &HashSet<String>,
    primary_only: bool,
) -> Vec<&'a TrackChoice> {
    let empty = HashSet::new();
    let unindexed = if prefer_file_edition {
        &empty
    } else {
        unindexed
    };
    let mut candidates: Vec<_> = index
        .release_tracks
        .values()
        .flatten()
        .chain(&index.tracks)
        .filter(|track| {
            order.contains(&track.source)
                && plausible(
                    input,
                    track,
                    index,
                    unindexed,
                    primary_only && !prefer_file_edition,
                )
        })
        .collect();
    if !primary_only
        && candidates
            .iter()
            .any(|track| name_matches(input, track, index))
    {
        candidates.retain(|track| name_matches(input, track, index));
    }
    let same_album = |track: &TrackChoice| {
        input
            .album
            .as_ref()
            .zip(track.album.as_ref())
            .is_some_and(|(a, b)| name_key(a) == name_key(b))
    };
    // A local file's tagged edition is material evidence, not merely a
    // playlist preference. Prefer that edition even if it is a single.
    if prefer_file_edition && candidates.iter().any(|track| same_album(track)) {
        candidates.retain(|track| same_album(track));
    }
    candidates.sort_by_key(|track| {
        (
            primary_only && !spotify_credit::matches(input, track, index),
            !exact_title(input, track),
            album_rank(track.release_type.as_deref()),
            !input
                .album
                .as_ref()
                .zip(track.album.as_ref())
                .is_some_and(|(a, b)| name_key(a) == name_key(b)),
            order.iter().position(|source| *source == track.source),
            input
                .duration_ms
                .map_or(0, |duration| duration.abs_diff(track.duration_ms)),
            track.id.as_str(),
        )
    });
    let mut seen = HashSet::new();
    candidates.retain(|track| seen.insert((&track.id, &track.root)));
    candidates
}

pub(super) async fn select(
    catalog: &Catalog,
    input: &TrackInput,
    index: &cache::Index,
    order: &[SourceId],
    prefer_file_edition: bool,
    unindexed: &HashSet<String>,
    primary_only: bool,
) -> Option<TrackChoice> {
    let ranked = rank(
        input,
        index,
        order,
        prefer_file_edition,
        unindexed,
        primary_only,
    );
    // Keep a deterministic bounded set; source and album preference are
    // represented in both ordering and prompt facts.
    let candidates: Vec<_> = ranked.into_iter().take(32).collect();
    let first = candidates.first()?;
    if candidates.len() > 1 || !exact_title(input, first) || !name_matches(input, first, index) {
        if let Some(settings) = catalog.ai_settings().await {
            let request = serde_json::json!({"input": input, "spotify_primary_only": primary_only, "unindexed_credits": unindexed.iter().collect::<std::collections::BTreeSet<_>>(), "candidates": candidates.iter().enumerate()
                .map(|(i,track)| serde_json::json!({"index":i,"track":track})).collect::<Vec<_>>()});
            match crate::ai::import_choice::choose(
                &catalog.database,
                &settings,
                request,
                candidates.len(),
                prefer_file_edition,
            )
            .await
            {
                Some(Some(selected)) => {
                    let chosen = candidates[selected];
                    // A different edition of the same recording must not win
                    // just because the model selected the single first.
                    let preferred = candidates.iter().copied().find(|track| {
                        !prefer_file_edition
                            && track.root == chosen.root
                            && crate::catalog::artist_evidence::search_cards::label(&track.title)
                                == crate::catalog::artist_evidence::search_cards::label(
                                    &chosen.title,
                                )
                            && track.duration_ms.abs_diff(chosen.duration_ms) <= 2500
                            && album_rank(track.release_type.as_deref())
                                < album_rank(chosen.release_type.as_deref())
                    });
                    return Some(preferred.unwrap_or(chosen).clone());
                }
                Some(None) => return None,
                None => {}
            }
        }
    }
    let same_spotify_track = primary_only
        && !prefer_file_edition
        && spotify_credit::matches(input, first, index)
        && candidates.iter().all(|other| {
            other.root == first.root
                && other.duration_ms.abs_diff(first.duration_ms) <= 2500
                && spotify_credit::title_matches(&other.title, &first.title)
        });
    (exact_title(input, first) && name_matches(input, first, index)
        || exact_title(input, first) && partial_credit_match(input, first, index, unindexed)
        || same_spotify_track)
        .then(|| (*first).clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_priority_and_version_conflicts_are_independent_of_source_order() {
        let candidate = |id: &str, album: &str, kind: &str, name: &str, duration| TrackChoice {
            id: id.into(),
            title: "Tune".into(),
            artists: vec![name.into()],
            album: Some(album.into()),
            release_type: Some(kind.into()),
            duration_ms: duration,
            root: "artist".into(),
            source: SourceId::Monochrome,
        };
        let mut index = cache::Index::new("artist".into(), vec![], false);
        index.tracks = vec![
            candidate("mc-t-1", "Tune", "single", "Artist", 125000),
            candidate("mc-t-2", "Full album", "album", "Artist", 125000),
            candidate("mc-t-3", "Live at the theatre", "album", "Artist", 125000),
            candidate("mc-t-4", "Full album", "album", "Namesake", 125000),
            candidate("mc-t-5", "Full album", "album", "Artist", 150000),
        ];
        let input = TrackInput {
            title: "Tune".into(),
            artists: vec!["Artist".into()],
            duration_ms: Some(125000),
            album: None,
        };
        let ranked = rank(
            &input,
            &index,
            &[SourceId::Monochrome],
            false,
            &HashSet::new(),
            false,
        );
        assert_eq!(
            ranked
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            vec!["mc-t-2", "mc-t-1"]
        );
        assert!(rank(
            &input,
            &index,
            &[SourceId::Deezer],
            false,
            &HashSet::new(),
            false
        )
        .is_empty());
    }

    #[test]
    fn missing_coartist_profiles_do_not_block_a_verified_track() {
        let input = TrackInput {
            title: "Tune".into(),
            artists: vec!["Unknown A".into(), "Artist".into(), "Unknown B".into()],
            duration_ms: None,
            album: Some("Full album".into()),
        };
        let create = |id: &str, title: &str, album: &str, artists: &[&str]| TrackChoice {
            id: id.into(),
            title: title.into(),
            artists: artists.iter().map(|name| (*name).into()).collect(),
            album: Some(album.into()),
            release_type: Some("album".into()),
            duration_ms: 125000,
            root: "artist".into(),
            source: SourceId::Monochrome,
        };
        let mut index = cache::Index::new("artist".into(), vec![], false);
        index.tracks = vec![
            create("mc-t-1", "Tune", "Full album", &["Artist"]),
            create("mc-t-2", "Tune", "Full album", &["Namesake"]),
            create("mc-t-3", "Tune", "Full album", &["Artist", "Unrelated"]),
            create("mc-t-4", "Tune (Live)", "Full album", &["Artist"]),
            create("mc-t-5", "Tune", "Other album", &["Artist"]),
        ];
        let order = [SourceId::Monochrome];
        let unindexed = HashSet::from(["unknown a".into(), "unknown b".into()]);
        let ranked = rank(&input, &index, &order, false, &unindexed, false);
        assert_eq!(
            ranked
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["mc-t-1"]
        );
        assert!(rank(
            &input,
            &index,
            &order,
            false,
            &HashSet::from(["unknown a".into()]),
            false,
        )
        .is_empty());
        assert!(
            rank(&input, &index, &order, true, &unindexed, false).is_empty(),
            "physical file credit checks remain strict"
        );
        index.tracks.push(create(
            "mc-t-6",
            "Tune",
            "Full album",
            &["Artist", "Unknown A", "Unknown B"],
        ));
        let ranked = rank(&input, &index, &order, false, &unindexed, false);
        assert_eq!(
            ranked
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["mc-t-6"]
        );
    }
}
