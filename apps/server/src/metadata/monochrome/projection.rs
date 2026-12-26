//! Map the anonymous public catalogue. No audio URLs or playable flag are consumed.
use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};
use meowwave_native_music::{discovery_id::Entity, monochrome_artwork::cover_url};
use serde_json::Value;

pub(super) fn id(value: &Value, field: &str) -> Option<u64> {
    fn decimal(value: &Value) -> Option<u64> {
        let raw = value.as_str()?;
        let id: u64 = raw.parse().ok()?;
        (id != 0 && raw == id.to_string()).then_some(id)
    }
    let typed = decimal(&value[field]);
    let canonical = decimal(&value["id"]);
    match (typed, canonical) {
        (Some(a), Some(b)) if a != b => None,
        (Some(a), _) | (_, Some(a)) => Some(a),
        _ => None,
    }
}

fn text(value: &Value, limit: usize) -> Option<String> {
    let str = value.as_str()?.trim();
    if str.is_empty() || str.chars().count() > limit || str.chars().any(char::is_control) {
        return None;
    }
    Some(str.to_owned())
}

fn image(value: &Value, allowed: bool) -> Option<String> {
    allowed
        .then(|| cover_url(value.as_str()?))
        .flatten()
        .map(Into::into)
}

pub(super) fn artist(value: &Value, pictures: bool) -> Option<DiscoveryArtist> {
    let number = id(value, "artistId")?;
    Some(DiscoveryArtist {
        id: Entity::Artist.monochrome(number),
        name: text(&value["name"], 128).or_else(|| text(&value["displayName"], 128))?,
        artwork: image(&value["avatar"], pictures),
        release_count: None,
    })
}

fn artists(value: &Value, pictures: bool) -> Vec<DiscoveryArtist> {
    let mut results = Vec::new();
    if let Some(rows) = value["artists"].as_array() {
        results.extend(rows.iter().take(20).filter_map(|row| artist(row, pictures)));
    }
    match (
        value["artistIds"].as_array(),
        value["artistNames"].as_array(),
    ) {
        (Some(ids), Some(names)) if results.is_empty() && ids.len() == names.len() => {
            results.extend(ids.iter().zip(names).take(20).filter_map(|(id, name)| {
                artist(&serde_json::json!({"artistId":id,"name":name}), pictures)
            }));
        }
        _ => {}
    }
    let mut seen = std::collections::HashSet::new();
    results.retain(|artist| seen.insert(artist.id.clone()));
    results
}

// A projected list may be useful for display even if raw credits were
// malformed or truncated. The release recording proof must never use it.
pub(super) fn complete_credits(value: &Value) -> bool {
    if let Some(rows) = value["artists"].as_array().filter(|rows| !rows.is_empty()) {
        return rows.len() <= 20 && rows.iter().all(|row| artist(row, false).is_some());
    }
    match (
        value["artistIds"].as_array(),
        value["artistNames"].as_array(),
    ) {
        (Some(ids), Some(names)) => {
            !ids.is_empty()
                && ids.len() <= 20
                && ids.len() == names.len()
                && ids.iter().zip(names).all(|(id, name)| {
                    artist(&serde_json::json!({"artistId":id,"name":name}), false).is_some()
                })
        }
        _ => false,
    }
}

pub(super) fn release(value: &Value, pictures: bool) -> Option<DiscoveryAlbum> {
    let number = id(value, "releaseId")?;
    let release_date = value["releaseDate"]
        .as_str()
        .and_then(|date| date.get(..10))
        .filter(|date| {
            time::Date::parse(date, &time::format_description::well_known::Iso8601::DATE).is_ok()
        })
        .map(str::to_owned);
    let release_type = value["releaseType"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|kind| matches!(kind.as_str(), "album" | "ep" | "single"));
    Some(DiscoveryAlbum {
        import_track_count: value["trackCount"].as_u64(),
        id: Entity::Album.monochrome(number),
        title: text(&value["title"], 300)?,
        artist: artists(value, pictures).into_iter().next(),
        artwork: image(&value["artwork"], pictures),
        release_date,
        release_type,
    })
}

/// On a requested artist's own page, the provider may put another lead
/// performer first on a collaborative release. The exact requested artist
/// credit is enough to scope this card; global release/track credits stay intact.
pub(super) fn release_for_artist(
    value: &Value,
    pictures: bool,
    owner: &DiscoveryArtist,
) -> Option<DiscoveryAlbum> {
    let mut album = release(value, pictures)?;
    if let Some(credit) = artists(value, pictures)
        .into_iter()
        .find(|credit| credit.id == owner.id)
    {
        album.artist = Some(credit);
    }
    Some(album)
}

pub(super) fn parent_id(value: &Value) -> Option<u64> {
    let raw = value["releaseId"].as_str()?;
    Entity::Album.monochrome_number(&format!("mc-a-{raw}"))
}

pub(super) fn isrc(value: &Value) -> Option<String> {
    let value = value["isrc"].as_str()?.to_ascii_uppercase();
    let b = value.as_bytes();
    (b.len() == 12
        && b[..2].iter().all(u8::is_ascii_uppercase)
        && b[2..5].iter().all(u8::is_ascii_alphanumeric)
        && b[5..].iter().all(u8::is_ascii_digit))
    .then_some(value)
}

pub(super) fn track(
    value: &Value,
    pictures: bool,
    album: Option<&DiscoveryAlbum>,
) -> Option<DiscoveryTrack> {
    let number = id(value, "trackId")?;
    let duration_ms = value["duration"]
        .as_u64()
        .filter(|duration| (1..=7_200_000).contains(duration))?;
    let mut credits = artists(value, pictures).into_iter();
    let primary = credits.next()?;
    Some(DiscoveryTrack {
        id: Entity::Track.monochrome(number),
        title: text(&value["title"], 300)?,
        artist: primary,
        contributors: Some(credits.collect()),
        album: album.cloned(),
        duration_ms,
        explicit: value["explicit"].as_bool(),
        search_aliases: None,
    })
}

pub(super) fn items<'a>(data: &'a Value, key: &str) -> &'a [Value] {
    data[key].as_array().map_or(&[], Vec::as_slice)
}

pub(super) fn positions(value: &Value) -> (u64, u64) {
    (
        value["discNumber"].as_u64().unwrap_or(u64::MAX),
        value["trackNumber"].as_u64().unwrap_or(u64::MAX),
    )
}
