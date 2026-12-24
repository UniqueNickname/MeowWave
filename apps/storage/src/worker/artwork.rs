//! Best-effort artist and album artwork from an unambiguous metadata match.
use std::{fs::File, io::Write, time::Duration};

use meowwave_native_music::matching::matches_metadata;
use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};
use reqwest::{Client, Url};
use serde_json::Value;

use super::{media, Target};
use crate::{hash_file, layout::Placement, Kind, Result, Storage};

const LIMIT: usize = 8 * 1024 * 1024;

pub(super) struct Sidecar {
    artist: bool,
    bytes: Vec<u8>,
}

fn image_url(value: &Value) -> Option<Url> {
    trusted_image_url(value.as_str()?)
}

fn trusted_image_url(raw: &str) -> Option<Url> {
    if raw.len() > 1024 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/images/")
        && url.query().is_none()
        && url.fragment().is_none()
        && url.host_str().is_some_and(|host| {
            host == "cdn-images.dzcdn.net" || host == "e-cdns-images.dzcdn.net"
        }))
    .then_some(url)
}

async fn bytes(client: &Client, url: Url, limit: usize) -> Option<Vec<u8>> {
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|size| size > limit as u64)
    {
        return None;
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > limit.saturating_sub(data.len()) {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

fn equal(left: &Value, right: &str) -> bool {
    left.as_str()
        .is_some_and(|value| value.trim().to_lowercase() == right.trim().to_lowercase())
}

fn unique<T: Ord>(values: impl Iterator<Item = T>) -> Option<T> {
    let mut values = values.collect::<Vec<_>>();
    values.sort_unstable();
    values.dedup();
    if values.len() == 1 {
        values.pop()
    } else {
        None
    }
}

pub(super) async fn known_album(target: &Target, limit: usize) -> Option<Vec<u8>> {
    let url = target
        .placement
        .artwork_url
        .as_deref()
        .and_then(trusted_image_url)?;
    let client = meowwave_native_music::http_builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    bytes(&client, url, limit).await
}

pub(super) async fn discover(
    target: &Target,
    placement: &mut Placement,
    policy: &SourceSnapshot,
) -> Vec<Sidecar> {
    let mut images = Vec::new();
    if !policy.allows(SourceOperation::Artwork, SourceId::Deezer) {
        return images;
    }
    if let Ok(client) = meowwave_native_music::http_builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
    {
        for (artist, url) in [
            (true, placement.artist_artwork_url.as_deref()),
            (false, placement.artwork_url.as_deref()),
        ] {
            let Some(url) = url.and_then(trusted_image_url) else {
                continue;
            };
            if let Some(bytes) = bytes(&client, url, LIMIT).await {
                images.push(Sidecar { artist, bytes });
            }
        }
    }
    if images.len() < 2 && policy.allows(SourceOperation::Metadata, SourceId::Deezer) {
        for image in lookup(target, placement).await {
            if !images
                .iter()
                .any(|existing| existing.artist == image.artist)
            {
                images.push(image);
            }
        }
    }
    images
}

async fn lookup(target: &Target, placement: &mut Placement) -> Vec<Sidecar> {
    let (Some(artist), Some(title), Some(duration)) = (
        placement.artist.as_deref(),
        target.title.as_deref(),
        target.duration_ms.or_else(|| {
            target
                .sources
                .iter()
                .find_map(|source| source.observed_duration_ms)
        }),
    ) else {
        return Vec::new();
    };
    let Ok(client) = meowwave_native_music::http_builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()
    else {
        return Vec::new();
    };
    let Ok(mut url) = Url::parse("https://api.deezer.com/search/track") else {
        return Vec::new();
    };
    url.query_pairs_mut()
        .append_pair("q", &format!("{artist} {title}"))
        .append_pair("limit", "25");
    let Some(data) = bytes(&client, url, 1024 * 1024).await else {
        return Vec::new();
    };
    let Ok(data) = serde_json::from_slice::<Value>(&data) else {
        return Vec::new();
    };
    let Some(rows) = data["data"].as_array() else {
        return Vec::new();
    };
    let matches = rows
        .iter()
        .filter(|row| {
            let (Some(name), Some(song), Some(seconds), Ok(expected)) = (
                row["artist"]["name"].as_str(),
                row["title"].as_str(),
                row["duration"].as_u64(),
                u64::try_from(duration),
            ) else {
                return false;
            };
            matches_metadata(
                artist,
                title,
                expected,
                name,
                song,
                seconds.saturating_mul(1000),
            )
        })
        .collect::<Vec<_>>();
    let artist_id = unique(
        matches
            .iter()
            .filter_map(|row| row["artist"]["id"].as_u64()),
    );
    let artist_url = artist_id.and_then(|_| {
        unique(
            matches
                .iter()
                .filter_map(|row| image_url(&row["artist"]["picture_big"])),
        )
    });
    if placement.album.is_none() {
        placement.album = unique(matches.iter().filter_map(|row| {
            row["album"]["title"]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
        }));
    }
    let album_url = placement.album.as_deref().and_then(|album| {
        unique(
            matches
                .iter()
                .filter(|row| equal(&row["album"]["title"], album))
                .filter_map(|row| image_url(&row["album"]["cover_big"])),
        )
    });
    let mut images = Vec::new();
    for (artist, url) in [(true, artist_url), (false, album_url)] {
        if let Some(url) = url {
            if let Some(bytes) = bytes(&client, url, LIMIT).await {
                images.push(Sidecar { artist, bytes });
            }
        }
    }
    images
}

pub(super) async fn save(
    storage: &Storage,
    placement: &Placement,
    image: Sidecar,
    budget: u64,
) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(storage.root.join("temporary"))?;
    file.write_all(&image.bytes)?;
    file.as_file().sync_all()?;
    let metadata = media::artwork(file.path())?;
    let (digest, size) = hash_file(&mut File::open(file.path())?)?;
    let path = if image.artist {
        placement.artist_path(&metadata)?
    } else {
        placement.relative_path(None, &metadata, &digest)?
    };
    storage.register_path(Kind::Artwork, &digest, &path).await?;
    storage
        .quarantine_corrupt(Kind::Artwork, &digest, size)
        .await?;
    storage
        .stage_with_budget(Kind::Artwork, file.path(), &digest, budget)
        .await
}
