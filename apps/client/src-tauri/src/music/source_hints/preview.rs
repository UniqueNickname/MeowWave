//! Review-only matching for discovery playback, never used for source hints.
use super::{valid_track, CandidateKey, ExternalTrack};
use meowwave_native_music::{source_assessment, MusicProvider};
use std::cmp::Reverse;

fn score(candidate: &CandidateKey, track: &ExternalTrack) -> Option<(u8, Reverse<u64>)> {
    let actual = track.duration_ms?;
    if !valid_track(track)
        || track.provider != MusicProvider::Youtube
        || !source_assessment::review_versions_compatible(&candidate.title, &track.title)
        || !source_assessment::reviewable_duration(candidate.duration_ms, actual)
        || candidate.matches(track)
    {
        return None;
    }
    let mut identity = track.clone();
    identity.duration_ms = Some(candidate.duration_ms);
    if candidate.matches(&identity) {
        return Some((90, Reverse(actual.abs_diff(candidate.duration_ms))));
    }
    std::iter::once((candidate.artist.as_str(), candidate.title.as_str()))
        .chain(candidate.search_aliases.iter().flat_map(|alias| {
            [
                (alias.artist.as_str(), alias.title.as_str()),
                (candidate.artist.as_str(), alias.title.as_str()),
            ]
        }))
        .filter_map(|(artist, title)| {
            source_assessment::preview_score(artist, title, candidate.duration_ms, track)
        })
        .max()
}

pub(super) fn rank(candidate: &CandidateKey, tracks: Vec<ExternalTrack>) -> Vec<ExternalTrack> {
    let mut ranked = tracks
        .into_iter()
        .filter_map(|track| score(candidate, &track).map(|score| (score, track)))
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(score, _)| Reverse(*score));
    ranked.into_iter().map(|(_, track)| track).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranking_keeps_unverified_karaoke_below_ordinary_uploads() {
        let target: CandidateKey = serde_json::from_value(serde_json::json!({
            "id": "123", "artist": "9Lana", "title": "BALALAIKA", "duration_ms": 190000
        }))
        .unwrap();
        let video = |id: &str, title: &str| ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: id.into(),
            title: title.into(),
            channel: Some("Uploader".into()),
            artists: Vec::new(),
            duration_ms: Some(192_000),
        };
        let ranked = rank(
            &target,
            vec![
                video(
                    "VJDRVEbAy4Y",
                    "【 ニコカラ】BALALAIKA／ 9Lana【ハモリ付き】",
                ),
                video("vd8SqlJiWZ0", "【ニコカラ】BALALAIKA ／ 9Lana off vocal"),
                video("abcdefghijk", "BALALAIKA／9Lana"),
            ],
        );
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[0].external_id, "abcdefghijk");
        assert_eq!(ranked[1].external_id, "VJDRVEbAy4Y");
    }

    #[test]
    fn ranking_excludes_exact_matches_and_wrong_versions() {
        let target: CandidateKey = serde_json::from_value(serde_json::json!({
            "id": "123", "artist": "Artist", "title": "Song", "duration_ms": 180000
        }))
        .unwrap();
        let video = |title: &str, duration| ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: title.into(),
            channel: Some("Artist - Topic".into()),
            artists: Vec::new(),
            duration_ms: Some(duration),
        };
        let ranked = rank(
            &target,
            vec![
                video("Song", 200_000),
                video("Song (Cover)", 180_000),
                video("Song", 180_000),
                video("Song", 190_000),
            ],
        );
        assert_eq!(
            ranked
                .iter()
                .map(|track| track.duration_ms)
                .collect::<Vec<_>>(),
            vec![Some(190_000), Some(200_000)]
        );
    }
}
