//! Prefer an exact catalog placement; fall back to tags on the verified file.
use std::{os::windows::ffi::OsStrExt, path::Path};

use base64::{engine::general_purpose::STANDARD, Engine};
use uuid::Uuid;
use windows::{
    core::HSTRING,
    Storage::StorageFile,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

use crate::auth::{
    catalog::{
        artwork::{self, Kind},
        external::ProfileScope,
    },
    sync_snapshot::open_database,
    AuthClient,
};

#[derive(Default)]
pub(crate) struct Metadata {
    pub(in crate::auth::local_audio) artist: String,
    pub(in crate::auth::local_audio) album: String,
    pub(in crate::auth::local_audio) year: Option<u32>,
    pub(in crate::auth::local_audio) disc: Option<u32>,
    pub(in crate::auth::local_audio) track: Option<u32>,
    pub(in crate::auth::local_audio) artwork_url: Option<String>,
    pub(in crate::auth::local_audio) artist_artwork_url: Option<String>,
    pub(in crate::auth::local_audio) cover: Option<Vec<u8>>,
}

#[derive(sqlx::FromRow)]
struct Placement {
    release_id: String,
    artist: Option<String>,
    album: String,
    release_date: Option<String>,
    disc: i64,
    position: i64,
}

fn positive(value: u32) -> Option<u32> {
    (value > 0).then_some(value)
}

fn year(value: u32) -> Option<u32> {
    (1000..=9999).contains(&value).then_some(value)
}

fn release_year(date: &str) -> Option<u32> {
    date.get(..4)?.parse().ok().and_then(year)
}

fn tags(path: &Path) -> Option<Metadata> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.ok()?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _apartment = Apartment;
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from_wide(&wide))
        .ok()?
        .join()
        .ok()?;
    let properties = file
        .Properties()
        .ok()?
        .GetMusicPropertiesAsync()
        .ok()?
        .join()
        .ok()?;
    let artist = properties
        .AlbumArtist()
        .ok()
        .map(|value| value.to_string_lossy())
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            properties
                .Artist()
                .ok()
                .map(|value| value.to_string_lossy())
        })
        .unwrap_or_default();
    Some(Metadata {
        artist,
        album: properties
            .Album()
            .ok()
            .map(|value| value.to_string_lossy())
            .unwrap_or_default(),
        year: properties.Year().ok().and_then(year),
        track: properties.TrackNumber().ok().and_then(positive),
        ..Metadata::default()
    })
}

async fn placement(scope: &ProfileScope, recording: Uuid) -> Option<Placement> {
    let mut db = open_database(&scope.path).await.ok()?;
    sqlx::query_as(
        "SELECT r.entity_id AS release_id,
                json_extract(r.payload,'$.release.artists[0].name') AS artist,
                json_extract(r.payload,'$.release.title') AS album,
                json_extract(r.payload,'$.release.release_date') AS release_date,
                json_extract(t.value,'$.disc') AS disc,
                json_extract(t.value,'$.position') AS position
         FROM cached_entities r, json_each(r.payload,'$.tracks') t
         WHERE r.kind='release' AND json_extract(t.value,'$.recording_id')=?
         ORDER BY CASE json_extract(r.payload,'$.release.type')
                    WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
                  release_date IS NULL, release_date, r.entity_id, disc, position LIMIT 1",
    )
    .bind(recording.to_string())
    .fetch_optional(&mut db)
    .await
    .ok()
    .flatten()
}

impl Metadata {
    pub(crate) async fn prepare(
        auth: &AuthClient,
        scope: &ProfileScope,
        recording: Uuid,
        artist: Option<&str>,
        path: &Path,
    ) -> Self {
        let path = path.to_owned();
        let mut metadata = tauri::async_runtime::spawn_blocking(move || tags(&path))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut release = None;
        if let Some(placement) = placement(scope, recording).await {
            release = Uuid::parse_str(&placement.release_id).ok();
            metadata.artist = placement.artist.unwrap_or_default();
            metadata.album = placement.album;
            metadata.year = placement.release_date.as_deref().and_then(release_year);
            metadata.disc = u32::try_from(placement.disc).ok().and_then(positive);
            metadata.track = u32::try_from(placement.position).ok().and_then(positive);
        }
        if let Ok(mut db) = open_database(&scope.path).await {
            if let Ok(Some(hint)) = crate::auth::catalog::display_metadata::read(
                &mut db,
                scope.device,
                &recording.to_string(),
            )
            .await
            {
                if metadata.artist.eq_ignore_ascii_case(&hint.artist) || release.is_none() {
                    metadata.artist_artwork_url = hint.artist_artwork_url;
                }
                if release.is_none() || hint.album.as_deref() == Some(metadata.album.as_str()) {
                    metadata.artwork_url = hint.artwork_url;
                }
                if release.is_none() {
                    if let Some(album) = hint.album {
                        metadata.album = album;
                    }
                    metadata.artist = hint.artist;
                }
            }
            if let Some(current) = crate::auth::catalog::projection::read_display(
                &mut db,
                scope.device,
                &recording.to_string(),
            )
            .await
            {
                if release.is_none() {
                    if let Some(name) = current["artists"][0]["name"]
                        .as_str()
                        .or_else(|| current["metadata"]["artist_label"].as_str())
                    {
                        metadata.artist = name.to_owned();
                    }
                    if let Some(album) = current["metadata"]["album_title"].as_str() {
                        metadata.album = album.to_owned();
                    }
                }
                if let Some(url) = current["metadata"]["artwork_url"].as_str() {
                    metadata.artwork_url = Some(url.to_owned());
                }
                if let Some(url) = current["artists"][0]["artwork"].as_str() {
                    metadata.artist_artwork_url = Some(url.to_owned());
                }
            }
        }
        if metadata.artist.trim().is_empty() {
            metadata.artist = artist.unwrap_or_default().to_owned();
        }
        // An unknown album is not a release. Never put an arbitrary recording
        // cover into a directory shared by unrelated unknown-album tracks.
        if !metadata.album.trim().is_empty() {
            let (kind, id) = match release {
                Some(id) => (Kind::Release, id),
                None => (Kind::Recording, recording),
            };
            metadata.cover = artwork::download_cover(auth, scope, kind, id)
                .await
                .ok()
                .flatten()
                .and_then(|url| {
                    let encoded = url.strip_prefix("data:image/webp;base64,")?;
                    STANDARD.decode(encoded).ok()
                });
        }
        metadata
    }
}
