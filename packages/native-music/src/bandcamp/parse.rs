//! Bounded projections of Bandcamp public responses. Never persist a media URL.
use reqwest::Url;
use serde_json::Value;

use crate::{ExternalTrack, MusicError, MusicProvider};

pub(super) fn canonical_key(url: &Url) -> Option<String> {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let artist = url.host_str()?.strip_suffix(".bandcamp.com")?;
    let slug = url.path().strip_prefix("/track/")?;
    let key = format!("{artist}/{slug}");
    page_url(&key)?;
    Some(key)
}

pub(super) fn page_url(key: &str) -> Option<Url> {
    let (artist, slug) = key.split_once('/')?;
    let segment = |s: &str, max: usize| {
        (1..=max).contains(&s.len())
            && !s.starts_with('-')
            && !s.ends_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    if !segment(artist, 63)
        || !segment(slug, 128)
        || matches!(artist, "www" | "api" | "daily" | "help" | "get" | "login")
    {
        return None;
    }
    Url::parse(&format!("https://{artist}.bandcamp.com/track/{slug}")).ok()
}

pub(super) fn descriptor(key: &str) -> Option<(u64, &str)> {
    let (id, route) = key.split_once(':')?;
    let number = id.parse::<u64>().ok().filter(|id| *id > 0)?;
    if id != number.to_string() {
        return None;
    }
    page_url(route)?;
    Some((number, route))
}

pub(super) fn media_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && matches!(url.host_str(), Some("t4.bcbits.com" | "t5.bcbits.com"))
        && url.path().starts_with("/stream/")
}

pub(super) struct Hint {
    pub(super) key: String,
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) artist: String,
}

pub(super) fn candidates(body: &[u8]) -> Result<Vec<Hint>, MusicError> {
    let root: Value = serde_json::from_slice(body).map_err(|_| MusicError::ProviderFailed)?;
    let rows = root
        .pointer("/auto/results")
        .and_then(Value::as_array)
        .ok_or(MusicError::ProviderFailed)?;
    let mut seen = std::collections::HashSet::new();
    Ok(rows
        .iter()
        .take(30)
        .filter_map(|row| {
            (row["type"].as_str() == Some("t")).then_some(())?;
            let id = row["id"].as_u64().filter(|id| *id > 0)?;
            let url = Url::parse(row["item_url_path"].as_str()?).ok()?;
            let key = canonical_key(&url)?;
            seen.insert((key.clone(), id)).then(|| Hint {
                key,
                id,
                name: label(&row["name"]).unwrap_or_default(),
                artist: label(&row["band_name"]).unwrap_or_default(),
            })
        })
        .take(8)
        .collect())
}

pub(super) fn attribute<'a>(html: &'a str, name: &str) -> Option<&'a str> {
    let start = html.find(name)? + name.len();
    let value = html[start..].trim_start();
    let quote = value.chars().next()?;
    matches!(quote, '"' | '\'').then_some(())?;
    value[1..].split_once(quote).map(|(value, _)| value)
}

pub(super) fn entities(mut input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    while let Some(i) = input.find('&') {
        result.push_str(&input[..i]);
        input = &input[i..];
        if let Some((name, rest)) = input[1..]
            .split_once(';')
            .filter(|(name, _)| name.len() <= 12)
        {
            let c = match name {
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                _ if name.starts_with("#x") => u32::from_str_radix(&name[2..], 16)
                    .ok()
                    .and_then(char::from_u32),
                _ if name.starts_with('#') => name[1..].parse().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(c) = c {
                result.push(c);
                input = rest;
                continue;
            }
        }
        result.push('&');
        input = &input[1..];
    }
    result.push_str(input);
    result
}

pub(super) fn enabled(value: &Value) -> bool {
    value.as_bool() == Some(true) || value.as_u64() == Some(1)
}

fn label(value: &Value) -> Option<String> {
    let s = value.as_str()?.trim();
    (!s.is_empty() && s.chars().count() <= 300 && !s.chars().any(char::is_control))
        .then(|| s.to_owned())
}

pub(super) struct Playable {
    pub(super) track: ExternalTrack,
    pub(super) stream: Url,
    pub(super) free_page: Option<Url>,
}

pub(super) fn detail(
    key: &str,
    expected_id: Option<u64>,
    html: &str,
) -> Result<Playable, MusicError> {
    let value = attribute(html, "data-tralbum=").ok_or(MusicError::ProviderUnavailable)?;
    let root: Value =
        serde_json::from_str(&entities(value)).map_err(|_| MusicError::ProviderFailed)?;
    if root["item_type"].as_str() != Some("track")
        || [
            "is_private_stream",
            "tralbum_subscriber_only",
            "album_is_preorder",
        ]
        .iter()
        .any(|name| enabled(&root[*name]))
        || enabled(&root["current"]["private"])
        || enabled(&root["current"]["killed"])
    {
        return Err(MusicError::ProviderUnavailable);
    }
    let id = root["id"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or(MusicError::ProviderFailed)?;
    if expected_id.is_some_and(|expected| id != expected) {
        return Err(MusicError::ProviderUnavailable);
    }
    let row = root["trackinfo"]
        .as_array()
        .and_then(|tracks| {
            tracks
                .iter()
                .find(|track| track["track_id"].as_u64() == Some(id))
        })
        .ok_or(MusicError::ProviderUnavailable)?;
    if !enabled(&row["streaming"])
        || [
            "is_preview",
            "is_preorder",
            "is_capped",
            "private",
            "is_draft",
            "unreleased_track",
            "album_preorder",
        ]
        .iter()
        .any(|name| enabled(&row[*name]))
    {
        return Err(MusicError::ProviderUnavailable);
    }
    let artist = label(&row["artist"])
        .or_else(|| label(&root["artist"]))
        .ok_or(MusicError::ProviderFailed)?;
    let title = label(&row["title"]).ok_or(MusicError::ProviderFailed)?;
    let duration = row["duration"]
        .as_f64()
        .filter(|d| d.is_finite() && (1.0..=1200.0).contains(d))
        .ok_or(MusicError::ProviderUnavailable)?;
    let stream = row
        .pointer("/file/mp3-128")
        .and_then(Value::as_str)
        .and_then(|s| Url::parse(s).ok())
        .filter(media_url)
        .ok_or(MusicError::ProviderUnavailable)?;
    Ok(Playable {
        track: ExternalTrack {
            provider: MusicProvider::Bandcamp,
            external_id: format!("{id}:{key}"),
            title,
            channel: None,
            artists: vec![artist],
            duration_ms: Some((duration * 1000.0).round() as u64),
        },
        stream,
        free_page: super::download::free_page(&root, row, id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_descriptor_and_media_destinations() {
        for input in [
            "www/song",
            "x/../track",
            "x.com/song",
            "x/song?token=y",
            "x/foo%2fbar",
            "x/song#x",
        ] {
            assert!(page_url(input).is_none(), "{input}");
        }
        assert!(canonical_key(
            &Url::parse("https://eva.bandcamp.com.evil.example/track/one").unwrap()
        )
        .is_none());
        assert!(!media_url(
            &Url::parse("https://t4.bcbits.com.evil.example/stream/x").unwrap()
        ));
        assert_eq!(
            canonical_key(&Url::parse("https://eva.bandcamp.com/track/one?from=share").unwrap())
                .as_deref(),
            Some("eva/one")
        );
    }

    #[test]
    fn autocomplete_retains_only_bounded_canonical_track_candidates() {
        let fixture = serde_json::json!({"auto":{"results":[
            {"type":"b","id":1,"item_url_path":"https://eva.bandcamp.com/track/one"},
            {"type":"t","id":42,"item_url_path":"https://eva.bandcamp.com/track/one?query=x"},
            {"type":"t","id":42,"item_url_path":"https://eva.bandcamp.com/track/one"},
            {"type":"t","id":43,"item_url_path":"https://other.example/track/one"}
        ]}});
        assert_eq!(
            candidates(&serde_json::to_vec(&fixture).unwrap())
                .unwrap()
                .into_iter()
                .map(|h| (h.key, h.id))
                .collect::<Vec<_>>(),
            vec![("eva/one".to_owned(), 42)]
        );
        assert!(candidates(b"{}").is_err());
        assert!(descriptor("042:eva/one").is_none());
    }

    #[test]
    fn requires_exact_identity_and_a_full_candidate_before_using_stream() {
        let root = serde_json::json!({"item_type":"track", "id":42, "artist":"Name & Name",
            "trackinfo":[{"track_id":42,"title":"Песня","duration":155.5,"streaming":1,
            "file":{"mp3-128":"https://t4.bcbits.com/stream/example"}}]});
        let page = |value: &Value| {
            format!(
                r#"<div data-tralbum="{}">"#,
                value
                    .to_string()
                    .replace('&', "&amp;")
                    .replace('"', "&quot;")
            )
        };
        let result = detail("eva/one", Some(42), &page(&root)).unwrap();
        assert_eq!(result.track.artists, ["Name & Name"]);
        assert_eq!(descriptor(&result.track.external_id), Some((42, "eva/one")));
        assert_eq!(result.track.duration_ms, Some(155500));
        assert!(detail("eva/one", Some(43), &page(&root)).is_err());
        for flag in [
            "is_private_stream",
            "tralbum_subscriber_only",
            "album_is_preorder",
        ] {
            let mut restricted = root.clone();
            restricted[flag] = Value::Bool(true);
            assert!(detail("eva/one", None, &page(&restricted)).is_err());
        }
        let mut preview = root.clone();
        preview["trackinfo"][0]["is_preview"] = Value::Bool(true);
        assert!(detail("eva/one", None, &page(&preview)).is_err());
        assert!(detail("eva/one", None, "<div>").is_err());
    }
}
