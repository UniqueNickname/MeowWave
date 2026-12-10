//! Narrow decoders for the public HTML/Next.js data contracts; never execute scripts.
use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use super::{media_host, origin, Candidate, ExternalTrack, MusicError, MusicProvider, Url};

fn label(value: &str, limit: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(limit)
        .collect()
}

fn candidate(
    provider: MusicProvider,
    id: String,
    title: &str,
    artist: &str,
    seconds: u64,
    url: Url,
) -> Option<Candidate> {
    let title = label(title, 300);
    let artist = label(artist, 128);
    if !provider.valid_id(&id)
        || title.is_empty()
        || artist.is_empty()
        || !(1..=1200).contains(&seconds)
        || !media_host(&url)
    {
        return None;
    }
    Some(Candidate {
        track: ExternalTrack {
            provider,
            external_id: id,
            title,
            channel: Some(artist),
            duration_ms: Some(seconds * 1000),
        },
        url,
    })
}

#[derive(Deserialize)]
struct FlightTrack {
    id: u64,
    title: String,
    artist: String,
    duration: u64,
    download: String,
}

fn flight_tracks(html: &str) -> Vec<Candidate> {
    let mut data = String::new();
    for (offset, marker) in html.match_indices("self.__next_f.push(").take(1000) {
        let chunk = &html[offset + marker.len()..];
        let value = serde_json::Deserializer::from_str(chunk)
            .into_iter::<Value>()
            .next();
        let Some(Ok(Value::Array(parts))) = value else {
            continue;
        };
        let Some(text) = parts.get(1).and_then(Value::as_str) else {
            continue;
        };
        if parts.first().and_then(Value::as_u64) == Some(1)
            && data.len().saturating_add(text.len()) <= super::PAGE_LIMIT
        {
            data.push_str(text);
        }
    }
    data.match_indices('{')
        .take(2000)
        .filter_map(|(offset, _)| {
            // Bound each attempted record decode; allow different JSON key orders.
            let end = offset.saturating_add(8192).min(data.len());
            let item = serde_json::Deserializer::from_slice(&data.as_bytes()[offset..end])
                .into_iter::<FlightTrack>()
                .next()?
                .ok()?;
            let url = Url::parse(&item.download).ok()?;
            if !url
                .host_str()
                .is_some_and(|host| super::numbered_host(host, "dwc", ".hitmos.fm"))
                || !url.path().ends_with(".mp3")
            {
                return None;
            }
            candidate(
                MusicProvider::HitmosFm,
                item.id.to_string(),
                &item.title,
                &item.artist,
                item.duration,
                url,
            )
        })
        .collect()
}

#[derive(Deserialize)]
struct HtmlTrack {
    id: String,
    artist: String,
    title: String,
    url: Option<String>,
}

fn quoted(input: &str) -> Option<(&str, &str)> {
    let quote = input.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let (value, rest) = input[1..].split_once(quote)?;
    Some((value, rest))
}

fn entities(input: &str) -> String {
    // Decode an attribute once. JSON escape sequences remain the JSON decoder's job.
    let mut result = String::new();
    let mut rest = input;
    while let Some((before, after)) = rest.split_once('&') {
        result.push_str(before);
        if let Some((entity, tail)) = after.split_once(';') {
            let decoded = match entity {
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "lt" => Some('<'),
                "gt" => Some('>'),
                _ => entity
                    .strip_prefix("#x")
                    .and_then(|number| u32::from_str_radix(number, 16).ok())
                    .or_else(|| {
                        entity
                            .strip_prefix('#')
                            .and_then(|number| number.parse().ok())
                    })
                    .and_then(char::from_u32),
            };
            if let Some(ch) = decoded {
                result.push(ch);
                rest = tail;
                continue;
            }
        }
        result.push('&');
        rest = after;
    }
    result.push_str(rest);
    result
}

fn duration(row: &str) -> Option<u64> {
    let (_, after) = row.split_once("track__fulltime")?;
    let (_, value) = after.split_once('>')?;
    let (time, _) = value.split_once('<')?;
    let mut total = 0_u64;
    let mut count = 0;
    for part in time.trim().split(':') {
        let value: u64 = part.parse().ok()?;
        if count > 0 && value >= 60 {
            return None;
        }
        total = total.checked_mul(60)?.checked_add(value)?;
        count += 1;
    }
    (2..=3).contains(&count).then_some(total)
}

fn full_url(value: &str, id: &str) -> Option<Url> {
    let base = origin(MusicProvider::Hitmoz).ok()?;
    let url = base.join(&entities(value)).ok()?;
    (media_host(&url)
        && url.host_str() == Some("ru.hitmoz.org")
        && url.path().starts_with("/get/music/")
        && url.path().ends_with(&format!("_{id}.mp3")))
    .then_some(url)
}

fn html_tracks(html: &str) -> Vec<Candidate> {
    html.split("data-musmeta=")
        .skip(1)
        .take(200)
        .filter_map(|section| {
            let (raw, row) = quoted(section.trim_start())?;
            let track: HtmlTrack = serde_json::from_str(&entities(raw)).ok()?;
            let id = track.id.strip_prefix("track-id-")?.to_owned();
            let url = row
                .split("<a ")
                .skip(1)
                .filter_map(|anchor| anchor.split_once('>').map(|(tag, _)| tag))
                .filter_map(|tag| tag.split_once("href=").map(|(_, tail)| tail))
                .filter_map(|tail| quoted(tail.trim_start()).map(|(value, _)| value))
                .find_map(|value| full_url(value, &id))
                .or_else(|| track.url.as_deref().and_then(|value| full_url(value, &id)))?;
            candidate(
                MusicProvider::Hitmoz,
                id,
                &track.title,
                &track.artist,
                duration(row)?,
                url,
            )
        })
        .collect()
}

pub(super) fn candidates(
    provider: MusicProvider,
    html: &str,
) -> Result<Vec<Candidate>, MusicError> {
    let items = match provider {
        MusicProvider::HitmosFm => flight_tracks(html),
        MusicProvider::Hitmoz => html_tracks(html),
        _ => return Err(MusicError::ProviderUnavailable),
    };
    let mut seen = HashSet::new();
    Ok(items
        .into_iter()
        .filter(|candidate| seen.insert(candidate.track.external_id.clone()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_decodes_public_records_and_rejects_untrusted_links() {
        let records = serde_json::json!([
            {"id": 123, "title": "Synthetic track", "artist": "Fixture", "duration": 120,
             "download": "https://dwc1.hitmos.fm/example.mp3"},
            {"id": 124, "title": "Wrong host", "artist": "Fixture", "duration": 120,
             "download": "https://dwc1.hitmos.fm.evil.test/example.mp3"}
        ]);
        let html = format!(
            "<script>self.__next_f.push({})</script>",
            serde_json::json!([1, records.to_string()])
        );
        let rows = candidates(MusicProvider::HitmosFm, &html).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track.external_id, "123");
        assert_eq!(rows[0].track.duration_ms, Some(120_000));
        assert!(candidates(MusicProvider::HitmosFm, "<html></html>")
            .unwrap()
            .is_empty());
    }

    #[test]
    fn html_uses_full_file_not_preview_and_decodes_entities() {
        let html = r#"<li data-musmeta='{"id":"track-id-42","artist":"A &amp; B","title":"Fixture","url":"/get/cuts/preview.mp3"}'>
        <div class="track__fulltime">03:10</div>
        <a href="/get/music/20260101/fixture_42.mp3"></a></li>"#;
        let rows = candidates(MusicProvider::Hitmoz, html).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].track.channel.as_deref(), Some("A & B"));
        assert_eq!(rows[0].track.duration_ms, Some(190_000));
        assert!(rows[0].url.path().starts_with("/get/music/"));
        let preview = html.replace("/get/music/", "/get/cuts/");
        assert!(candidates(MusicProvider::Hitmoz, &preview)
            .unwrap()
            .is_empty());
    }
}
