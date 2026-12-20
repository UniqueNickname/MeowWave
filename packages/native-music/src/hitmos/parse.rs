//! Narrow decoders for the public Next.js data contract; never execute scripts.
use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use super::{media_host, Candidate, ExternalTrack, MusicError, MusicProvider, Url};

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
            artists: Vec::new(),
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
            if !url.host_str().is_some_and(|host| {
                super::numbered_host(host, "dwc", ".hitmos.fm")
                    || super::numbered_host(host, "dw", ".hitmos.fm")
            }) || !url.path().ends_with(".mp3")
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

pub(super) fn candidates(
    provider: MusicProvider,
    html: &str,
) -> Result<Vec<Candidate>, MusicError> {
    let items = match provider {
        MusicProvider::HitmosFm => flight_tracks(html),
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
}
