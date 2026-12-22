use super::*;
use crate::metadata::deezer::DiscoveryTrack;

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

fn plausible(input: &TrackInput, track: &TrackChoice, index: &cache::Index) -> bool {
    if !crate::catalog::artist_evidence::localized::compatible_import_versions(
        &input.title,
        input.album.as_deref(),
        &track.title,
        track.album.as_deref(),
    ) || !name_matches(input, track, index)
        || track.duration_ms == 0
        || input
            .duration_ms
            .is_some_and(|duration| duration.abs_diff(track.duration_ms) > 5000)
    {
        return false;
    }
    // A localized title may be a candidate only with sufficient corroboration.
    exact_title(input, track)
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
) -> Vec<&'a TrackChoice> {
    let mut candidates: Vec<_> = index
        .release_tracks
        .values()
        .flatten()
        .chain(&index.tracks)
        .filter(|track| order.contains(&track.source) && plausible(input, track, index))
        .collect();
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
) -> Option<TrackChoice> {
    let ranked = rank(input, index, order, prefer_file_edition);
    // Keep a deterministic bounded set; source and album preference are
    // represented in both ordering and prompt facts.
    let candidates: Vec<_> = ranked.into_iter().take(32).collect();
    let first = candidates.first()?;
    if candidates.len() > 1 || !exact_title(input, first) {
        if let Some(settings) = catalog.ai_settings().await {
            let request = serde_json::json!({"input": input, "candidates": candidates.iter().enumerate()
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
    exact_title(input, first).then(|| (*first).clone())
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
        let ranked = rank(&input, &index, &[SourceId::Monochrome], false);
        assert_eq!(
            ranked
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            vec!["mc-t-2", "mc-t-1"]
        );
        assert!(rank(&input, &index, &[SourceId::Deezer], false).is_empty());
    }
}
