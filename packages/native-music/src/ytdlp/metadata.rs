//! Convert extractor metadata into bounded recording candidates.
use serde::Deserialize;
use serde_json::json;

use crate::search_trace;

use super::{ExternalTrack, MusicError, MusicProvider, MAX_DURATION, RESULT_LIMIT};

#[derive(Deserialize)]
struct SearchResponse {
    entries: Vec<Option<Entry>>,
}

#[derive(Deserialize)]
struct Entry {
    id: Option<String>,
    title: Option<String>,
    track: Option<String>,
    artist: Option<String>,
    artists: Option<Vec<String>>,
    creator: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    duration: Option<f64>,
    live_status: Option<String>,
}

fn clean_label(value: Option<String>, max: usize) -> Option<String> {
    let value: String = value?
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect();
    (!value.trim().is_empty()).then_some(value)
}

fn version_marker(value: &str) -> bool {
    let lower = value.to_lowercase();
    crate::source_assessment::has_alternate_marker(value)
        || lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word,
                "live"
                    | "cover"
                    | "remix"
                    | "karaoke"
                    | "instrumental"
                    | "acoustic"
                    | "slowed"
                    | "nightcore"
                    | "reverb"
                    | "sped"
                    | "demo"
                    | "remaster"
                    | "clean"
                    | "censored"
                    | "explicit"
                    | "reaction"
                    | "tribute"
                    | "mashup"
                    | "カラオケ"
                    | "インスト"
                    | "кавер"
                    | "ремикс"
                    | "лайв"
            )
        })
}

pub(super) fn parse_results(
    provider: MusicProvider,
    bytes: &[u8],
) -> Result<Vec<ExternalTrack>, MusicError> {
    parse_results_with_limit(provider, bytes, RESULT_LIMIT)
}

pub(super) fn parse_results_with_limit(
    provider: MusicProvider,
    bytes: &[u8],
    limit: usize,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let response: SearchResponse = serde_json::from_slice(bytes).map_err(|error| {
        eprintln!(
            "meowwave: yt-dlp invalid search JSON: {:?}",
            error.classify()
        );
        MusicError::ProviderFailed
    })?;
    search_trace::event("extractor_result_count", || {
        json!({"provider": provider, "entries": response.entries.len(),
            "null_entries": response.entries.iter().filter(|entry| entry.is_none()).count(),
            "result_limit": limit})
    });
    let mut seen = std::collections::HashSet::new();
    Ok(response
        .entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            search_trace::event("extractor_candidate", || {
                json!({
                    "provider": provider,
                    "external_id": entry.id.as_deref().and_then(|id| {
                        search_trace::source_id(provider, id.strip_prefix("soundcloud:tracks:").unwrap_or(id))
                    }),
                    "raw_title": entry.title.as_deref().map(|name| search_trace::label(name, 300)),
                    "tagged_title": entry.track.as_deref().map(|name| search_trace::label(name, 300)),
                    "raw_artist": entry.artist.as_deref().map(|name| search_trace::label(name, 128)),
                    "raw_channel": entry.channel.as_deref().map(|name| search_trace::label(name, 300)),
                    "duration_seconds": entry.duration,
                    "live": matches!(entry.live_status.as_deref(), Some("is_live" | "is_upcoming")),
                })
            });
            let Some(id) = entry.id else {
                rejected(provider, None, "missing_id");
                return None;
            };
            let id = if provider == MusicProvider::Soundcloud {
                id.strip_prefix("soundcloud:tracks:")
                    .unwrap_or(&id)
                    .to_owned()
            } else {
                id
            };
            if !provider.valid_id(&id) {
                rejected(provider, None, "invalid_id");
                return None;
            }
            let raw = clean_label(entry.title, 300);
            let tagged = clean_label(entry.track, 300);
            let title = match (raw, tagged) {
                (Some(raw), Some(tagged)) if version_marker(&raw) && raw != tagged => {
                    raw
                }
                (raw, tagged) => match tagged.or(raw) {
                    Some(title) => title,
                    None => {
                        rejected(provider, Some(&id), "missing_title");
                        return None;
                    }
                },
            };
            let artists: Vec<String> = entry
                .artists
                .filter(|artists| !artists.is_empty())
                .or_else(|| entry.artist.clone().map(|artist| vec![artist]))
                .unwrap_or_default()
                .into_iter()
                .take(20)
                .filter_map(|artist| clean_label(Some(artist), 128))
                .collect();
            let channel = clean_label(entry.channel.or(entry.uploader), 300)
                .or_else(|| clean_label(entry.creator, 128))
                .or_else(|| clean_label(Some(artists.join(", ")), 128))
                .or_else(|| clean_label(entry.artist, 128));
            let Some(seconds) = entry.duration else {
                rejected(provider, Some(&id), "missing_duration");
                return None;
            };
            let reason = if !seconds.is_finite() || !(1.0..=MAX_DURATION).contains(&seconds) {
                Some("duration_outside_supported_range")
            } else if matches!(entry.live_status.as_deref(), Some("is_live" | "is_upcoming")) {
                Some("live_or_upcoming")
            } else if !seen.insert(id.clone()) {
                Some("duplicate_source")
            } else {
                None
            };
            if let Some(reason) = reason {
                rejected(provider, Some(&id), reason);
                return None;
            }
            Some(ExternalTrack {
                provider,
                external_id: id,
                title,
                channel,
                artists,
                duration_ms: Some((seconds * 1000.0).round() as u64),
            })
        })
        .take(limit)
        .collect())
}

fn rejected(provider: MusicProvider, id: Option<&str>, reason: &str) {
    search_trace::event(
        "extractor_candidate_rejected",
        || json!({"provider": provider, "external_id": id, "reason": reason}),
    );
}

// Query similarity is only a network-budget heuristic, not identity proof.
fn query_words(value: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn relevance(query: &[String], name: &str) -> usize {
    let words = query_words(name);
    if words.is_empty() || query.is_empty() {
        return 0;
    }
    let overlap = words.iter().filter(|word| query.contains(word)).count();
    let suffix = (1..=words.len().min(query.len()))
        .rev()
        .find(|&len| {
            words
                .windows(len)
                .any(|part| part == &query[query.len() - len..])
        })
        .unwrap_or(0);
    // Exact trailing title is stronger than repeating query tokens in a
    // verbose upload name. Use unique overlap and a precision term.
    let exact = usize::from(query.ends_with(&words));
    exact * 1_000 + suffix * 20 + overlap * 10 / words.len()
}

pub(super) fn incomplete_video_ids(
    bytes: &[u8],
    query: &str,
    music: bool,
    titles: &[String],
) -> Vec<String> {
    let Ok(response) = serde_json::from_slice::<SearchResponse>(bytes) else {
        return Vec::new();
    };
    let words = query_words(query);
    let mut ranked = response
        .entries
        .into_iter()
        .flatten()
        .filter(|entry| {
            (entry.duration.is_none()
                || (entry.artist.is_none()
                    && entry.artists.is_none()
                    && (!music
                        || (entry.channel.is_none()
                            && entry.uploader.is_none()
                            && entry.creator.is_none()))))
                && !matches!(
                    entry.live_status.as_deref(),
                    Some("is_live" | "is_upcoming")
                )
        })
        .filter_map(|entry| {
            let id = entry.id?;
            if !MusicProvider::Youtube.valid_id(&id) {
                return None;
            }
            let name = entry
                .track
                .as_deref()
                .or(entry.title.as_deref())
                .unwrap_or_default();
            // The title is independent of the artist/query. For plain
            // discovery searches without identity context retain query ranking.
            let expected = titles.iter().map(String::as_str).collect::<Vec<_>>();
            let expected = if expected.is_empty() {
                vec![query]
            } else {
                expected
            };
            let compatible = |raw: &str| {
                expected
                    .iter()
                    .any(|title| crate::matching::versions::compatible(title, raw))
            };
            if !compatible(name) || entry.title.as_deref().is_some_and(|raw| !compatible(raw)) {
                return None;
            }
            let score = expected
                .iter()
                .map(|title| {
                    let exact = usize::from(crate::matching::title_matches(
                        crate::matching::display_title(title),
                        crate::matching::display_title(name),
                    ));
                    exact * 10_000 + relevance(&query_words(title), name)
                })
                .max()
                .unwrap_or(0)
                .max(relevance(&words, name));
            let credit = entry
                .artist
                .as_deref()
                .or(entry.channel.as_deref())
                .unwrap_or_default();
            // For ordinary video search, only hydrate a title hit with
            // incomplete musical credits, not arbitrary channel matches.
            if !music && score == 0 {
                return None;
            }
            let score = score * 10 + relevance(&words, credit);
            (score > 0).then_some((score, id))
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut seen = std::collections::HashSet::new();
    ranked
        .into_iter()
        .filter_map(|(_, id)| seen.insert(id.clone()).then_some(id))
        .take(RESULT_LIMIT)
        .collect()
}

pub(super) fn parse_video(bytes: &[u8]) -> Result<Vec<ExternalTrack>, MusicError> {
    let entry: serde_json::Value =
        serde_json::from_slice(bytes).map_err(|_| MusicError::ProviderFailed)?;
    let wrapped = serde_json::to_vec(&serde_json::json!({"entries": [entry]}))
        .map_err(|_| MusicError::ProviderFailed)?;
    parse_results(MusicProvider::Youtube, &wrapped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matching::matches_track;

    #[test]
    fn recording_search_can_include_a_video_beyond_the_first_ten_results() {
        let mut entries = (0..10)
            .map(|index| serde_json::json!({"id": format!("video{index:06}"), "title": "Other", "duration": 190}))
            .collect::<Vec<_>>();
        entries.push(serde_json::json!({"id": "S2Xu6_XWy4M", "title": "【MV】 「BALALAIKA」 / 9Lana", "channel": "9Lana", "duration": 190}));
        let bytes = serde_json::to_vec(&serde_json::json!({"entries": entries})).unwrap();
        let limit = super::super::RECORDING_VIDEO_LIMIT;
        let tracks = parse_results_with_limit(MusicProvider::Youtube, &bytes, limit).unwrap();
        assert_eq!(
            parse_results(MusicProvider::Youtube, &bytes).unwrap().len(),
            10
        );
        assert_eq!(tracks.len(), 11);
        assert!(matches_track("9Lana", "BALALAIKA", 190_000, &tracks[10]));
    }

    #[test]
    fn hydration_prioritizes_title_over_provider_order() {
        let data = serde_json::json!({"entries": [
            {"id":"aaaaaaaaaaa","title":"Other Song"},
            {"id":"bbbbbbbbbbb","title":"Another Song"},
            {"id":"ccccccccccc","title":"Third Song"},
            {"id":"ddddddddddd","title":"UN APEX From Solo Leveling"}
        ]});
        assert_eq!(
            incomplete_video_ids(
                data.to_string().as_bytes(),
                "TK from Ling tosite sigure UN-APEX",
                true,
                &[],
            )[0],
            "ddddddddddd"
        );
    }

    #[test]
    fn exact_title_beats_karaoke_and_other_versions() {
        let data = serde_json::json!({"entries": [
            {"id":"aaaaaaaaaaa","title":"Chainsaw Blood (Piano Version)"},
            {"id":"bbbbbbbbbbb","title":"Chainsaw Blood (Karaoke)"},
            {"id":"ccccccccccc","title":"Chainsaw Blood (Short ver.)"},
            {"id":"ddddddddddd","title":"Chainsaw Blood"}
        ]});
        assert_eq!(
            incomplete_video_ids(
                data.to_string().as_bytes(),
                "Vaundy Chainsaw Blood",
                true,
                &[]
            ),
            ["ddddddddddd"]
        );
    }

    #[test]
    fn extractor_credits_preserve_non_primary_artists() {
        let data = serde_json::json!({"entries":[{
            "id":"abcdefghijk", "title":"Reset", "duration":182,
            "artists":["Aya Ishihara","Takami Asano","ATLUS GAME MUSIC","Hirth","Takami Asano"],
            "channel":"Release - Topic"
        }]});
        let rows = parse_results(MusicProvider::Youtube, data.to_string().as_bytes()).unwrap();
        assert_eq!(rows[0].artists[1], "Takami Asano");
        assert!(matches_track("Takami Asano", "Reset", 182_000, &rows[0]));
        let data = serde_json::json!({"entries":[{
            "id":"abcdefghijk", "title":"Reset", "duration":182,
            "channel":"Other, Takami Asano"
        }]});
        let rows = parse_results(MusicProvider::Youtube, data.to_string().as_bytes()).unwrap();
        assert!(rows[0].artists.is_empty());
        assert!(!matches_track("Takami Asano", "Reset", 182_000, &rows[0]));
    }

    #[test]
    fn distinguishes_provider_authentication_from_generic_failure() {
        use std::io::Write;

        let mut stderr = tempfile::tempfile().unwrap();
        stderr.write_all(b"ERROR: Sign in to confirm").unwrap();
        assert_eq!(
            super::super::report_stderr(&mut stderr),
            MusicError::ProviderAuthenticationRequired
        );
        let mut stderr = tempfile::tempfile().unwrap();
        stderr.write_all(b"ERROR: unspecified failure").unwrap();
        assert_eq!(
            super::super::report_stderr(&mut stderr),
            MusicError::ProviderFailed
        );
    }
}
