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
    lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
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
                (Some(raw), Some(tagged)) if version_marker(&raw) && !version_marker(&tagged) => {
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
                .flat_map(|artist| {
                    artist
                        .split(',')
                        .filter_map(|credit| clean_label(Some(credit.to_owned()), 128))
                        .take(20)
                        .collect::<Vec<_>>()
                })
                .take(20)
                .collect();
            let artist = clean_label(Some(artists.join(", ")), 128)
                .or_else(|| clean_label(entry.artist, 128))
                .or_else(|| clean_label(entry.creator, 128))
                .or_else(|| clean_label(entry.channel.or(entry.uploader), 128));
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
                channel: artist,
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

pub(super) fn incomplete_video_ids(bytes: &[u8]) -> Vec<String> {
    let Ok(response) = serde_json::from_slice::<SearchResponse>(bytes) else {
        return Vec::new();
    };
    response
        .entries
        .into_iter()
        .flatten()
        .filter(|entry| {
            (entry.duration.is_none()
                || (entry.channel.is_none()
                    && entry.artist.is_none()
                    && entry.artists.is_none()
                    && entry.uploader.is_none()
                    && entry.creator.is_none()))
                && !matches!(
                    entry.live_status.as_deref(),
                    Some("is_live" | "is_upcoming")
                )
        })
        .filter_map(|entry| entry.id)
        .filter(|id| MusicProvider::Youtube.valid_id(id))
        .take(3)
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
