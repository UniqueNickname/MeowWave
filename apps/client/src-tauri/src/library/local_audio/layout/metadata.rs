//! Prefer an exact catalog placement; fall back to tags on the verified file.
use crate::library::local_profile::ProfileScope;
use std::{os::windows::ffi::OsStrExt, path::Path};

use base64::{engine::general_purpose::STANDARD, Engine};
use uuid::Uuid;
use windows::{
    core::HSTRING,
    Storage::StorageFile,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

use crate::{
    auth::AuthClient,
    library::{
        catalog::artwork::{self, Kind},
        profile_db::open_database,
    },
};

#[derive(Default)]
pub(crate) struct Metadata {
    pub(in crate::library::local_audio) artist: String,
    pub(in crate::library::local_audio) album: String,
    pub(in crate::library::local_audio) year: Option<u32>,
    pub(in crate::library::local_audio) disc: Option<u32>,
    pub(in crate::library::local_audio) track: Option<u32>,
    pub(in crate::library::local_audio) artwork_url: Option<String>,
    pub(in crate::library::local_audio) artist_artwork_url: Option<String>,
    pub(in crate::library::local_audio) cover: Option<Vec<u8>>,
    pub(in crate::library::local_audio) catalog_payload: Option<String>,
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
        Self::prepare_inner(auth, scope, recording, artist, path, None).await
    }

    pub(crate) async fn prepare_for_file(
        auth: &AuthClient,
        scope: &ProfileScope,
        target: &crate::library::catalog::file_import::FileRecording,
        path: &Path,
    ) -> Self {
        Self::prepare_inner(
            auth,
            scope,
            target.id,
            target.artist.as_deref(),
            path,
            Some(target),
        )
        .await
    }

    async fn prepare_inner(
        auth: &AuthClient,
        scope: &ProfileScope,
        recording: Uuid,
        artist: Option<&str>,
        path: &Path,
        target: Option<&crate::library::catalog::file_import::FileRecording>,
    ) -> Self {
        let mut metadata = if target.is_some() {
            // A user's tags cannot rename the selected catalog recording.
            Metadata::default()
        } else {
            let path = path.to_owned();
            tauri::async_runtime::spawn_blocking(move || tags(&path))
                .await
                .ok()
                .flatten()
                .unwrap_or_default()
        };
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
            if let Ok(Some(hint)) = crate::library::catalog::display_metadata::read(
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
            if let Some(current) = crate::library::catalog::projection::read_display(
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
        if let Some(target) = target {
            let value = |key: &str| target.metadata[key].as_str().map(str::to_owned);
            if release.is_none() {
                if let Some(name) = target.artist.clone().or_else(|| value("artist_label")) {
                    metadata.artist = name;
                }
                if let Some(album) = value("album_title") {
                    metadata.album = album;
                }
                metadata.disc = target.disc.or(metadata.disc);
                metadata.track = target.position.or(metadata.track);
                metadata.year = value("release_date")
                    .as_deref()
                    .and_then(release_year)
                    .or(metadata.year);
                metadata.artwork_url = value("artwork_url").or(metadata.artwork_url);
            }
            metadata.artist_artwork_url = target
                .artist_artwork
                .clone()
                .or(metadata.artist_artwork_url);
            metadata.catalog_payload = Some(target.payload.clone());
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
