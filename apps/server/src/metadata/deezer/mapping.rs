use std::collections::HashSet;

use reqwest::Url;
use serde_json::Value;

use super::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};

pub(super) fn valid_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn id(value: &Value) -> Option<String> {
    let id = value.get("id")?.as_u64()?.to_string();
    valid_id(&id).then_some(id)
}

fn text(value: &Value, key: &str, max: usize) -> Option<String> {
    let text = value.get(key)?.as_str()?.trim();
    if text.is_empty() || text.chars().count() > max || text.chars().any(char::is_control) {
        return None;
    }
    Some(text.to_owned())
}

fn artwork(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        let raw = text(value, key, 1024)?;
        let url = Url::parse(&raw).ok()?;
        (url.scheme() == "https"
            && url.host_str() == Some("cdn-images.dzcdn.net")
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && url.path().starts_with("/images/")
            && url.query().is_none()
            && url.fragment().is_none()
            && !url.path().contains("00000000000000000000000000000000"))
        .then_some(raw)
    })
}

pub(super) fn artist(value: &Value) -> Option<DiscoveryArtist> {
    Some(DiscoveryArtist {
        id: id(value)?,
        name: text(value, "name", 128)?,
        artwork: artwork(
            value,
            &[
                "picture_big",
                "picture_xl",
                "picture_medium",
                "picture_small",
            ],
        ),
        release_count: value.get("nb_album").and_then(Value::as_u64),
    })
}

pub(super) fn album(value: &Value, fallback: Option<&DiscoveryArtist>) -> Option<DiscoveryAlbum> {
    Some(DiscoveryAlbum {
        import_track_count: value["nb_tracks"].as_u64(),
        id: id(value)?,
        title: text(value, "title", 300)?,
        artist: value
            .get("artist")
            .and_then(artist)
            .or_else(|| fallback.cloned()),
        artwork: artwork(
            value,
            &[
                "cover_medium",
                "cover_big",
                "cover_xl",
                "cover_small",
                "cover",
            ],
        ),
        release_type: text(value, "record_type", 32).map(|kind| match kind.as_str() {
            "album" | "single" | "ep" => kind,
            _ => "other".to_owned(),
        }),
        release_date: text(value, "release_date", 10).filter(|date| {
            let bytes = date.as_bytes();
            bytes.len() == 10
                && bytes.iter().enumerate().all(|(index, byte)| {
                    if index == 4 || index == 7 {
                        *byte == b'-'
                    } else {
                        byte.is_ascii_digit()
                    }
                })
        }),
    })
}

// Exact track detail is usable as complete credit evidence only when the
// provider actually supplied the untruncated, well-formed contributor list.
pub(super) fn complete_recording_credits(value: &Value) -> bool {
    artist(&value["artist"]).is_some()
        && value["contributors"].as_array().is_some_and(|list| {
            !list.is_empty() && list.len() <= 50 && list.iter().all(|row| artist(row).is_some())
        })
}

pub(super) fn track(value: &Value, fallback: Option<&DiscoveryAlbum>) -> Option<DiscoveryTrack> {
    let primary = value
        .get("artist")
        .and_then(artist)
        .or_else(|| fallback.and_then(|album| album.artist.clone()))?;
    let duration = value.get("duration")?.as_u64()?;
    if !(1..=1200).contains(&duration) {
        return None;
    }
    let contributors = value
        .get("contributors")
        .and_then(Value::as_array)
        .map(|values| {
            let mut seen = HashSet::new();
            std::iter::once(primary.clone())
                .chain(values.iter().take(50).filter_map(artist))
                .filter(|artist| seen.insert(artist.id.clone()))
                .collect()
        });
    let album = match (value.get("album").and_then(|v| album(v, None)), fallback) {
        (Some(mut item), Some(known)) if item.id == known.id => {
            item.artwork = item.artwork.or_else(|| known.artwork.clone());
            Some(item)
        }
        (Some(item), _) => Some(item),
        (None, fallback) => fallback.cloned(),
    };
    Some(DiscoveryTrack {
        id: id(value)?,
        title: text(value, "title", 300)?,
        artist: primary,
        contributors,
        album,
        duration_ms: duration * 1000,
        explicit: value.get("explicit_lyrics").and_then(Value::as_bool),
        search_aliases: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn complete_credits_distinguish_exact_detail_from_album_summary() {
        let primary = json!({"id": 1, "name": "Artist"});
        let guest = json!({"id": 2, "name": "Guest"});
        assert!(!complete_recording_credits(&json!({"artist": primary})));
        assert!(!complete_recording_credits(
            &json!({"artist": primary, "contributors": []})
        ));
        assert!(!complete_recording_credits(
            &json!({"artist": primary, "contributors": [guest, {"name":"Invalid"}]})
        ));
        assert!(!complete_recording_credits(
            &json!({"artist": primary, "contributors": vec![guest.clone(); 51]})
        ));
        assert!(complete_recording_credits(
            &json!({"artist": primary, "contributors": [primary.clone(), guest]})
        ));
    }
}
