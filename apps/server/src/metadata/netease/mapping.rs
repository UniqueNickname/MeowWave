//! Only catalog fields and validated covers enter the catalog. Upstream audio is discarded.
use std::collections::HashSet;

use meowwave_native_music::{discovery_id::Entity, netease_artwork::cover_url};
use serde_json::Value;

use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};

pub(super) fn rows<'a>(data: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    data[field].as_array().into_iter().flatten().take(500)
}

pub(super) fn unique<T>(values: impl IntoIterator<Item = T>, key: impl Fn(&T) -> &str) -> Vec<T> {
    let mut seen = HashSet::new();
    values
        .into_iter()
        .filter(|item| seen.insert(key(item).to_owned()))
        .collect()
}

fn text(value: &Value, limit: usize) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= limit && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn id(value: &Value, kind: Entity) -> Option<String> {
    let id = value["id"].as_u64()?;
    (id > 0).then(|| kind.netease(id))
}

fn artwork(value: &Value, fields: &[&str]) -> Option<String> {
    fields
        .iter()
        .find_map(|field| cover_url(value[*field].as_str()?).map(|url| url.to_string()))
}

pub(super) fn artist_aliases(value: &Value) -> Vec<String> {
    ["alias", "alia", "transNames"]
        .into_iter()
        .flat_map(|field| value[field].as_array().into_iter().flatten())
        .filter_map(|alias| text(alias, 128))
        .take(8)
        .collect()
}

pub(super) fn artist(value: &Value) -> Option<DiscoveryArtist> {
    Some(DiscoveryArtist {
        id: id(value, Entity::Artist)?,
        name: text(&value["name"], 128)?,
        artwork: artwork(value, &["picUrl", "img1v1Url"]),
        release_count: value["albumSize"].as_u64().filter(|n| *n > 0),
    })
}

pub(super) fn album(value: &Value) -> Option<DiscoveryAlbum> {
    let release_date = value["publishTime"]
        .as_i64()
        .filter(|ms| *ms > 0)
        .and_then(|ms| time::OffsetDateTime::from_unix_timestamp(ms / 1000).ok())
        // NetEase publishes release days at local midnight (China, UTC+08).
        // Reading the epoch as a UTC date moves those releases back one day.
        .and_then(|value| value.checked_add(time::Duration::hours(8)))
        .map(|value| value.date().to_string());
    let release_type = match value["type"].as_str() {
        Some("Single" | "单曲") => Some("single"),
        Some("EP/Single") if value["size"].as_u64() == Some(1) => Some("single"),
        Some("EP" | "EP/Single") => Some("ep"),
        Some("专辑" | "Album") => Some("album"),
        _ => None,
    }
    .map(str::to_owned);
    Some(DiscoveryAlbum {
        import_track_count: value["size"].as_u64(),
        id: id(value, Entity::Album)?,
        title: text(&value["name"], 300)?,
        artist: artist(&value["artist"]).or_else(|| rows(value, "artists").find_map(artist)),
        artwork: artwork(value, &["picUrl", "blurPicUrl"]),
        release_date,
        release_type,
    })
}

/// The requested artist can be a credited co-artist, not only the first
/// listed performer. Use that exact ID on this artist's page only.
pub(super) fn album_for_artist(value: &Value, owner: &DiscoveryArtist) -> Option<DiscoveryAlbum> {
    let mut edition = album(value)?;
    if let Some(credit) = rows(value, "artists")
        .filter_map(artist)
        .find(|credit| credit.id == owner.id)
    {
        edition.artist = Some(credit);
    }
    Some(edition)
}

pub(super) fn track(value: &Value) -> Option<DiscoveryTrack> {
    let duration_ms = value["duration"]
        .as_u64()
        .or_else(|| value["dt"].as_u64())?;
    if !(1_000..=1_200_000).contains(&duration_ms) {
        return None;
    }
    let artists_field = if value["artists"].is_array() {
        "artists"
    } else {
        "ar"
    };
    let artists = unique(
        rows(value, artists_field).take(16).filter_map(artist),
        |v| &v.id,
    );
    let artist = artists.first()?.clone();
    let mut album = album(&value["album"]).or_else(|| album(&value["al"]));
    if let Some(album) = &mut album {
        if album.artist.is_none() {
            album.artist = Some(artist.clone());
        }
    }
    Some(DiscoveryTrack {
        id: id(value, Entity::Track)?,
        title: text(&value["name"], 300)?,
        artist,
        contributors: Some(artists),
        album,
        duration_ms,
        explicit: None,
        search_aliases: None,
    })
}
