//! LRCLIB adapter: only high-confidence metadata matches are accepted.
use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::lrc::parse_lrc;
use super::provider::{
    CachePolicy, LicensePolicy, LyricsProvider, ProviderCapabilities, ProviderPolicy,
    ResolvedLyrics,
};
use super::{LyricsError, LyricsFormat, LyricsLine, LyricsQuery, LyricsText};

pub fn lrclib_provider(enabled: bool) -> ProviderPolicy {
    ProviderPolicy {
        name: "lrclib".into(),
        capabilities: ProviderCapabilities {
            supports_plain: true,
            supports_lrc: true,
            search_by_metadata: true,
            search_by_external_id: true,
        },
        cache_policy: CachePolicy::Permanent,
        license: LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        enabled,
    }
}

pub struct LrclibAdapter {
    policy: ProviderPolicy,
}

impl LrclibAdapter {
    /// Validate a previously selected provider record against a current query.
    /// No network request is performed.
    pub fn decode_original(
        query: &LyricsQuery,
        original: &str,
    ) -> Result<ResolvedLyrics, LyricsError> {
        let adapter = Self::new(true);
        if query.external_id.is_some() {
            adapter.decode(query, original.as_bytes())
        } else {
            adapter.decode(query, format!("[{original}]").as_bytes())
        }
    }

    /// Single-record metadata lookup, independent of the search index.
    pub(super) fn exact_url(&self, query: &LyricsQuery) -> Result<Url, LyricsError> {
        self.policy.check_query(query)?;
        validate_query(query)?;
        let mut url = Url::parse("https://lrclib.net/api/get")
            .map_err(|_| LyricsError::LyricsUnavailable)?;
        url.query_pairs_mut()
            .append_pair("track_name", &query.title)
            .append_pair("artist_name", &query.artist);
        if let Some(album) = query.album.as_ref() {
            url.query_pairs_mut().append_pair("album_name", album);
        }
        if let Some(duration) = query.duration_ms {
            url.query_pairs_mut()
                .append_pair("duration", &((duration as f64) / 1000.0).to_string());
        }
        Ok(url)
    }

    pub(super) fn decode_exact(
        &self,
        query: &LyricsQuery,
        bytes: &[u8],
    ) -> Result<ResolvedLyrics, LyricsError> {
        self.policy.check_query(query)?;
        validate_query(query)?;
        let track = serde_json::from_slice(bytes).map_err(|_| LyricsError::LyricsUnavailable)?;
        select_track(query, vec![track], false)
    }

    pub fn new(enabled: bool) -> Self {
        Self {
            policy: lrclib_provider(enabled),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Track {
    id: u64,
    track_name: String,
    artist_name: String,
    #[serde(default)]
    album_name: Option<String>,
    duration: f64,
    #[serde(default)]
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn validate_query(query: &LyricsQuery) -> Result<(), LyricsError> {
    let valid = |value: &str| {
        !value.trim().is_empty() && value.len() <= 512 && !value.chars().any(char::is_control)
    };
    if !valid(&query.title)
        || !valid(&query.artist)
        || query.album.as_deref().is_some_and(|value| !valid(value))
        || query
            .external_id
            .as_deref()
            .is_some_and(|id| id.parse::<u64>().ok().filter(|id| *id != 0).is_none())
        || query.duration_ms.is_some_and(|duration| duration == 0)
    {
        return Err(LyricsError::LyricsUnavailable);
    }
    // Metadata-only matching needs a duration. For non-original versions,
    // insist on an explicit version marker, or a separately verified ID.
    if query.external_id.is_none() {
        if query.duration_ms.is_none() {
            return Err(LyricsError::LyricsUnavailable);
        }
        if let Some(kind) = query.version_kind.as_deref() {
            if kind != "original"
                && kind != "unknown"
                && !normalized(&query.title).contains(&normalized(kind))
                && !query
                    .album
                    .as_deref()
                    .is_some_and(|album| normalized(album).contains(&normalized(kind)))
            {
                return Err(LyricsError::LyricsUnavailable);
            }
        }
    }
    Ok(())
}

impl LyricsProvider for LrclibAdapter {
    fn policy(&self) -> &ProviderPolicy {
        &self.policy
    }

    fn request_url(&self, query: &LyricsQuery) -> Result<Url, LyricsError> {
        self.policy.check_query(query)?;
        validate_query(query)?;
        if let Some(id) = query.external_id.as_ref() {
            let mut url = Url::parse("https://lrclib.net/api/get")
                .map_err(|_| LyricsError::LyricsUnavailable)?;
            url.path_segments_mut()
                .map_err(|_| LyricsError::LyricsUnavailable)?
                .push(id);
            return Ok(url);
        }
        let mut url = Url::parse("https://lrclib.net/api/search")
            .map_err(|_| LyricsError::LyricsUnavailable)?;
        url.query_pairs_mut()
            .append_pair("track_name", &query.title)
            .append_pair("artist_name", &query.artist);
        if let Some(album) = query.album.as_ref() {
            url.query_pairs_mut().append_pair("album_name", album);
        }
        Ok(url)
    }

    fn decode(&self, query: &LyricsQuery, bytes: &[u8]) -> Result<ResolvedLyrics, LyricsError> {
        self.policy.check_query(query)?;
        validate_query(query)?;
        if query.external_id.is_some() {
            return self.decode_exact(query, bytes);
        }
        let rows: Vec<serde_json::Value> = serde_json::from_slice(bytes).map_err(|error| {
            eprintln!(
                "Lyrics: LRCLIB search JSON {:?} at {}:{}",
                error.classify(),
                error.line(),
                error.column()
            );
            LyricsError::LyricsUnavailable
        })?;
        let mut tracks = Vec::with_capacity(rows.len());
        let mut incomplete = false;
        for row in rows {
            match serde_json::from_value::<Track>(row) {
                Ok(track) => tracks.push(track),
                Err(_) => incomplete = true,
            }
        }
        if incomplete {
            eprintln!("Lyrics: LRCLIB search contained incompatible records");
        }
        select_track(query, tracks, incomplete)
    }
}

fn select_track(
    query: &LyricsQuery,
    tracks: Vec<Track>,
    incomplete: bool,
) -> Result<ResolvedLyrics, LyricsError> {
    type MatchRank = (bool, u64, bool);
    let mut best: Option<(MatchRank, LyricsText, Track)> = None;
    let mut ambiguous = false;
    for track in tracks {
        let Some(distance) = match_distance(query, &track) else {
            continue;
        };
        let Some(text) = track_text(&track) else {
            continue;
        };
        let other_album = query.album.as_deref().is_some_and(|album| {
            track
                .album_name
                .as_deref()
                .is_none_or(|candidate| normalized(album) != normalized(candidate))
        });
        let rank = (other_album, distance, text.format != LyricsFormat::Lrc);
        match best.as_ref() {
            None => best = Some((rank, text, track)),
            Some((previous, old_text, _)) => {
                if rank < *previous {
                    best = Some((rank, text, track));
                    ambiguous = false;
                } else if rank == *previous && text != *old_text {
                    ambiguous = true;
                }
            }
        }
    }
    if ambiguous {
        return Err(LyricsError::LyricsNotFound);
    }
    let (_, text, track) = best.ok_or(if incomplete {
        LyricsError::LyricsUnavailable
    } else {
        LyricsError::LyricsNotFound
    })?;
    let original = serde_json::to_string(&track).map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(ResolvedLyrics { text, original })
}

fn match_distance(query: &LyricsQuery, track: &Track) -> Option<u64> {
    if track.id == 0
        || track.instrumental
        || !track.duration.is_finite()
        || track.duration <= 0.0
        || track.duration > 86_400.0
        || normalized(&track.track_name) != normalized(&query.title)
        || normalized(&track.artist_name) != normalized(&query.artist)
        || query
            .external_id
            .as_deref()
            .is_some_and(|id| id.parse::<u64>().ok() != Some(track.id))
    {
        return None;
    }
    let distance = query.duration_ms.map_or(0, |duration| {
        duration.abs_diff((track.duration * 1000.0).round() as u64)
    });
    (distance <= 2_000).then_some(distance)
}

fn track_text(track: &Track) -> Option<LyricsText> {
    if let Some(text) = track.synced_lyrics.as_deref().and_then(parse_lrc) {
        return Some(text);
    }
    let plain = track.plain_lyrics.as_deref()?;
    if plain.trim().is_empty() {
        return None;
    }
    Some(LyricsText {
        format: LyricsFormat::Plain,
        lines: plain
            .lines()
            .map(|line| LyricsLine {
                timestamp_ms: None,
                text: line.to_owned(),
            })
            .collect(),
        offset_ms: 0,
    })
}

#[cfg(test)]
mod tests;
