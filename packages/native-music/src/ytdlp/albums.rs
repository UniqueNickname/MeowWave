//! Bounded official album metadata lookup, never an artist-wide upload scan.
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use super::*;

const ALBUM_LIMIT: usize = 100;
const LOOKUP_LIMIT: usize = 3;

fn key(value: &str) -> String {
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

fn same_title(expected: &str, actual: &str) -> bool {
    let expected = key(expected);
    let actual = key(actual);
    !expected.is_empty()
        && (expected == actual || actual.strip_prefix("album") == Some(expected.as_str()))
}

fn valid_album_id(id: &str) -> bool {
    (id.starts_with("MPRE") || id.starts_with("MPAD") || id.starts_with("OLAK5uy_"))
        && (12..=100).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn album_ids(bytes: &[u8], title: &str) -> Vec<String> {
    let Ok(data) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let Some(rows) = data.get("entries").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut exact = Vec::new();
    let mut unknown = Vec::new();
    for row in rows {
        let Some(id) = row.get("id").and_then(Value::as_str) else {
            continue;
        };
        let id = id.strip_prefix("VL").unwrap_or(id);
        if !valid_album_id(id) {
            continue;
        }
        let target = match row.get("title").and_then(Value::as_str) {
            Some(actual) if same_title(title, actual) => &mut exact,
            // yt-dlp returns browse IDs without titles for music album search.
            None | Some("") => &mut unknown,
            _ => continue,
        };
        if !target.iter().any(|existing| existing == id) {
            target.push(id.to_owned());
        }
    }
    if exact.len() == 1 {
        return exact;
    }
    if !exact.is_empty() {
        return Vec::new();
    }
    unknown.truncate(LOOKUP_LIMIT);
    unknown
}

fn playlist(bytes: &[u8], title: &str) -> Result<Vec<ExternalTrack>, MusicError> {
    let data: Value = serde_json::from_slice(bytes).map_err(|_| MusicError::ProviderFailed)?;
    let id = data.get("id").and_then(Value::as_str).unwrap_or_default();
    let actual = data
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let count = data
        .get("entries")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    if !valid_album_id(id) || !same_title(title, actual) || !(1..=ALBUM_LIMIT).contains(&count) {
        crate::search_trace::event("album_listing_rejected", || {
            serde_json::json!({
                "title": crate::search_trace::label(actual, 300),
                "expected_title": crate::search_trace::label(title, 300),
                "count": count,
                "valid_album_id": valid_album_id(id),
                "title_matches": same_title(title, actual),
            })
        });
        eprintln!(
            "meowwave: album listing rejected: title={actual:?}, expected={title:?}, count={count}"
        );
        return Ok(Vec::new());
    }
    let tracks = metadata::parse_results_with_limit(MusicProvider::Youtube, bytes, ALBUM_LIMIT)?;
    // Position evidence is unusable when any track is missing or duplicated.
    if tracks.len() != count {
        crate::search_trace::event(
            "album_listing_incomplete",
            || serde_json::json!({"expected_count": count, "actual_count": tracks.len()}),
        );
        eprintln!(
            "meowwave: album listing incomplete: {} of {count}",
            tracks.len()
        );
    }
    Ok(if tracks.len() == count {
        tracks
    } else {
        Vec::new()
    })
}

pub(super) fn search(
    title: &str,
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let mut url = reqwest::Url::parse("https://music.youtube.com/search")
        .map_err(|_| MusicError::ProviderFailed)?;
    url.query_pairs_mut().append_pair("q", title);
    url.set_fragment(Some("albums"));
    let bytes = listing(url.as_str(), "10", &current)?;
    let ids = album_ids(&bytes, title);
    eprintln!(
        "meowwave: album search found {} candidate releases",
        ids.len()
    );
    let mut matched: Option<Vec<ExternalTrack>> = None;
    for id in ids {
        if !current() {
            return Err(MusicError::ProviderFailed);
        }
        let url = if id.starts_with("MP") {
            format!("https://music.youtube.com/browse/{id}")
        } else {
            format!("https://music.youtube.com/playlist?list={id}")
        };
        let Ok(bytes) = listing(&url, "101", &current) else {
            continue;
        };
        let tracks = playlist(&bytes, title)?;
        if tracks.is_empty() {
            continue;
        }
        if let Some(previous) = &matched {
            if !previous
                .iter()
                .map(|track| &track.external_id)
                .eq(tracks.iter().map(|track| &track.external_id))
            {
                eprintln!("meowwave: album search returned ambiguous releases");
                return Ok(Vec::new());
            }
        } else {
            matched = Some(tracks);
        }
    }
    Ok(matched.unwrap_or_default())
}

fn listing(url: &str, limit: &str, current: impl Fn() -> bool) -> Result<Vec<u8>, MusicError> {
    let mut command = command();
    command.args([
        "--flat-playlist",
        "--skip-download",
        "--dump-single-json",
        "--playlist-end",
        limit,
        "--",
        url,
    ]);
    run(&mut command, Duration::from_secs(30), current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_search_rejects_unrelated_or_ambiguous_editions() {
        let bytes = br#"{"entries":[
            {"id":"MPREb123456789","title":"Game (Original Soundtrack)"},
            {"id":"PL123456789123","title":"Game Original Soundtrack"},
            {"id":"MPREb123456780","title":"Game 2 Original Soundtrack"}
        ]}"#;
        assert_eq!(
            album_ids(bytes, "Game Original SoundTrack"),
            vec!["MPREb123456789".to_owned()]
        );
        let ambiguous = br#"{"entries":[
            {"id":"MPREb123456789","title":"Game"},
            {"id":"MPREb123456780","title":"Game"}
        ]}"#;
        assert!(album_ids(ambiguous, "Game").is_empty());
    }

    #[test]
    fn titleless_album_search_rows_are_resolved_by_browse_id() {
        let bytes = br#"{"entries":[
            {"id":"MPREb123456789","title":null},
            {"id":"VLOLAK5uy_123456789"},
            {"id":"PL123456789123"},
            {"id":"MPAD123456789","title":"Unrelated"}
        ]}"#;
        assert_eq!(
            album_ids(bytes, "Game"),
            vec!["MPREb123456789".to_owned(), "OLAK5uy_123456789".to_owned()]
        );
    }

    #[test]
    fn missing_entries_never_shift_album_positions() {
        let data = serde_json::json!({
            "id":"OLAK5uy_123456789",
            "title":"Album - Game",
            "entries":[
                {"id":"0kwzs0N2cAY","title":"Reset","duration":182},
                {"id":"VnQSyO0m_2Y","title":"通常 -jingle-","duration":48}
            ]
        });
        let tracks = playlist(data.to_string().as_bytes(), "Game").unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[1].title, "通常 -jingle-");
        let mut missing = data;
        missing["entries"][0] = Value::Null;
        assert!(playlist(missing.to_string().as_bytes(), "Game")
            .unwrap()
            .is_empty());
    }
}
