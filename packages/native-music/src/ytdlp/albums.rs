//! Bounded official album metadata lookup, never an artist-wide upload scan.
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use super::*;

const ALBUM_LIMIT: usize = 100;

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
    (id.starts_with("MPRE") || id.starts_with("OLAK5uy_"))
        && (12..=100).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn album_id(bytes: &[u8], title: &str) -> Option<String> {
    let data: Value = serde_json::from_slice(bytes).ok()?;
    let mut matches = data.get("entries")?.as_array()?.iter().filter_map(|row| {
        let id = row.get("id")?.as_str()?;
        let actual = row.get("title")?.as_str()?;
        (valid_album_id(id) && same_title(title, actual)).then_some(id)
    });
    let id = matches.next()?;
    matches.all(|other| other == id).then(|| id.to_owned())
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
        return Ok(Vec::new());
    }
    let tracks = metadata::parse_results_with_limit(MusicProvider::Youtube, bytes, ALBUM_LIMIT)?;
    // Position evidence is unusable when any track is missing or duplicated.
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
    let Some(id) = album_id(&bytes, title) else {
        return Ok(Vec::new());
    };
    let url = if id.starts_with("MPRE") {
        format!("https://music.youtube.com/browse/{id}")
    } else {
        format!("https://music.youtube.com/playlist?list={id}")
    };
    let bytes = listing(&url, "101", &current)?;
    playlist(&bytes, title)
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
            album_id(bytes, "Game Original SoundTrack").as_deref(),
            Some("MPREb123456789")
        );
        let ambiguous = br#"{"entries":[
            {"id":"MPREb123456789","title":"Game"},
            {"id":"MPREb123456780","title":"Game"}
        ]}"#;
        assert!(album_id(ambiguous, "Game").is_none());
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
