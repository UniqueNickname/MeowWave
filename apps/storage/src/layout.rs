//! Human-readable storage paths, with digest identity kept in the registry.
use std::path::{Path, PathBuf};

use meowwave_native_music::media_layout::{
    collision_path, LayoutPolicy, Placement as MediaPlacement,
};
use serde::Deserialize;
use serde_json::Value;

use super::{ensure_directory, safe_metadata, valid_digest, Kind, Result, Storage};

#[derive(Clone, Default, Deserialize)]
pub(crate) struct Placement {
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    release_date: Option<String>,
    disc: Option<i64>,
    track: Option<i64>,
    pub(crate) artwork_url: Option<String>,
    pub(crate) artist_artwork_url: Option<String>,
}

mod repair;
pub use repair::RepairSummary;

const POLICY: LayoutPolicy = LayoutPolicy::Storage;

impl Placement {
    fn media_placement(&self) -> MediaPlacement<'_> {
        MediaPlacement {
            policy: POLICY,
            artist: self.artist.as_deref().unwrap_or_default(),
            album: self.album.as_deref().unwrap_or_default(),
            year: self
                .release_date
                .as_deref()
                .and_then(|date| date.get(..4))
                .filter(|year| year.bytes().all(|b| b.is_ascii_digit())),
            disc: self
                .disc
                .filter(|n| (1..=99999).contains(n))
                .map(|n| n as u32),
            track: self
                .track
                .filter(|n| (1..=99999).contains(n))
                .map(|n| n as u32),
        }
    }

    /// For an exact client copy, fill only absent placement information from
    /// authenticated, hash-verified media bytes. Never replace catalog identity.
    pub(crate) async fn complete_from_file(&mut self, path: &Path) {
        let missing_artist = missing_name(&self.artist, "Unknown artist");
        let missing_album = missing_name(&self.album, "Unknown album");
        if !missing_artist
            && !missing_album
            && self.release_date.is_some()
            && self.disc.is_some()
            && self.track.is_some()
        {
            return;
        }
        let path = path.to_owned();
        let tags = tokio::task::spawn_blocking(move || {
            if !safe_metadata(&path).ok()?.is_file() {
                return None;
            }
            meowwave_native_music::local_audio_scan::read_layout_tags(
                std::fs::File::open(path).ok()?,
            )
        })
        .await
        .ok()
        .flatten();
        if let Some(tags) = tags {
            if missing_artist {
                self.artist = tags
                    .album_artists
                    .into_iter()
                    .next()
                    .or_else(|| tags.artists.into_iter().next());
            }
            let matching_album = missing_album
                || self
                    .album
                    .as_deref()
                    .zip(tags.album.as_deref())
                    .is_some_and(|(catalog, file)| {
                        catalog.trim().eq_ignore_ascii_case(file.trim())
                    });
            if missing_album {
                self.album = tags
                    .album
                    .filter(|value| !value.eq_ignore_ascii_case("Unknown album"));
            }
            if matching_album && self.album.is_some() {
                self.release_date = self
                    .release_date
                    .take()
                    .or_else(|| tags.year.map(|year| year.to_string()));
                self.disc = self.disc.or(tags.disc.map(i64::from));
                self.track = self.track.or(tags.track.map(i64::from));
            }
        }
    }

    pub(crate) fn relative_path(
        &self,
        title: Option<&str>,
        media: &Value,
        digest: &str,
    ) -> Result<String> {
        if !valid_digest(digest) {
            return Err("invalid digest".into());
        }
        let placement = self.media_placement();
        if media["kind"] == "artwork" {
            return Ok(placement.cover_path(artwork_extension(media)?));
        }
        let extension = media["container"]
            .as_str()
            .filter(|ext| matches!(*ext, "m4a" | "mp3" | "flac" | "wav" | "aac" | "ogg"))
            .ok_or("invalid container")?;
        Ok(placement.track_path(title.unwrap_or_default(), &digest[..12], extension, None))
    }

    pub(crate) fn artist_path(&self, media: &Value) -> Result<String> {
        Ok(self
            .media_placement()
            .artist_path(artwork_extension(media)?))
    }
}

fn missing_name(value: &Option<String>, placeholder: &str) -> bool {
    value.as_deref().is_none_or(|value| {
        value.trim().is_empty() || value.trim().eq_ignore_ascii_case(placeholder)
    })
}

fn artwork_extension(media: &Value) -> Result<&'static str> {
    match media["mime_type"].as_str() {
        Some("image/jpeg") => Ok("jpg"),
        Some("image/png") => Ok("png"),
        Some("image/webp") => Ok("webp"),
        _ => Err("invalid artwork format".into()),
    }
}

pub(crate) fn resolve(root: &Path, relative: &str) -> Result<PathBuf> {
    let parts: Vec<_> = relative.split('/').collect();
    if !(2..=3).contains(&parts.len())
        || POLICY.is_internal_name(parts[0])
        || parts.iter().any(|part| !POLICY.valid_component(part))
    {
        return Err("invalid library path".into());
    }
    let mut path = root.to_owned();
    for part in &parts[..parts.len() - 1] {
        path.push(part);
        ensure_directory(&path)?;
    }
    path.push(parts[parts.len() - 1]);
    Ok(path)
}

fn occupied(path: &Path) -> std::io::Result<bool> {
    match safe_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl Storage {
    pub(crate) async fn register_path(
        &self,
        kind: Kind,
        digest: &str,
        relative: &str,
    ) -> Result<()> {
        if !valid_digest(digest) {
            return Err("invalid digest".into());
        }
        let kind = kind.directory();
        // A missing/deleted object can be placed again using improved metadata.
        // Never change the path of a file that still exists.
        let existing: Option<String> =
            sqlx::query_scalar("SELECT relative_path FROM object_paths WHERE kind=? AND digest=?")
                .bind(kind)
                .bind(digest)
                .fetch_optional(&self.database)
                .await?;
        let staged: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM staged_objects WHERE kind=? AND digest=?)",
        )
        .bind(kind)
        .bind(digest)
        .fetch_one(&self.database)
        .await?;
        if existing.is_some() || staged {
            let previous = self.object_path(kind, digest).await?;
            if occupied(&previous)? {
                return Ok(());
            }
        }
        if existing.as_deref() == Some(relative) {
            return Ok(());
        }
        let path = resolve(&self.root, relative)?;
        let reserved: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM object_paths WHERE relative_path=?)")
                .bind(relative)
                .fetch_one(&self.database)
                .await?;
        let relative = if reserved || occupied(&path)? {
            collision_path(relative, digest).ok_or("missing extension")?
        } else {
            relative.to_owned()
        };
        let path = resolve(&self.root, &relative)?;
        if occupied(&path)? {
            return Err("library path already occupied".into());
        }
        sqlx::query(
            "INSERT INTO object_paths VALUES (?, ?, ?)
             ON CONFLICT(kind,digest) DO UPDATE SET relative_path=excluded.relative_path",
        )
        .bind(kind)
        .bind(digest)
        .bind(relative)
        .execute(&self.database)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn named_layout_keeps_unicode_and_real_extensions() {
        let placement = Placement {
            artist: Some("AHUB".into()),
            album: Some("うろん".into()),
            release_date: Some("2025-01-01".into()),
            disc: Some(1),
            track: Some(1),
            ..Placement::default()
        };
        let hash = "a".repeat(64);
        assert_eq!(
            placement
                .relative_path(Some("うろん"), &json!({"container":"m4a"}), &hash)
                .unwrap(),
            "AHUB/2025 - うろん/1-01 - うろん.m4a"
        );
        assert_eq!(
            placement
                .artist_path(&json!({"mime_type":"image/jpeg"}))
                .unwrap(),
            "AHUB/artist.jpg"
        );
        assert_eq!(
            placement
                .relative_path(
                    None,
                    &json!({"kind":"artwork","mime_type":"image/png"}),
                    &hash
                )
                .unwrap(),
            "AHUB/2025 - うろん/cover.png"
        );
    }

    #[tokio::test]
    async fn verified_flac_tags_fill_missing_album_without_merging_distinct_releases() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};
        let root = tempfile::tempdir().unwrap();
        // Short synthesized silence, with independent embedded album tags.
        for (encoded, album) in [
            ("ZkxhQwAAACISABIAAAANAAANCsRA8AAAETrqd1mm6BHm3yxYfVK3laE2hAAAtQwAAABMYXZmNjEuNy4xMDMIAAAAEwAAAHRpdGxlPUZpeHR1cmUgVHJhY2sYAAAAYXJ0aXN0PTlMYW5hIGZlYXQuIEd1ZXN0EQAAAEFMQlVNQVJUSVNUPTlMYW5hDwAAAGFsYnVtPVRVUk4gT1ZFUgkAAABkYXRlPTIwMjQNAAAAVFJBQ0tOVU1CRVI9MgwAAABESVNDTlVNQkVSPTEUAAAAZW5jb2Rlcj1MYXZmNjEuNy4xMDP/+HkIABE5jAAAAMQN", "TURN OVER"),
            ("ZkxhQwAAACISABIAAAANAAANCsRA8AAAETrqd1mm6BHm3yxYfVK3laE2hAAAtAwAAABMYXZmNjEuNy4xMDMIAAAAEwAAAHRpdGxlPUZpeHR1cmUgVHJhY2sYAAAAYXJ0aXN0PTlMYW5hIGZlYXQuIEd1ZXN0EQAAAEFMQlVNQVJUSVNUPTlMYW5hDgAAAGFsYnVtPU9ubHkgV2F5CQAAAGRhdGU9MjAyNA0AAABUUkFDS05VTUJFUj0yDAAAAERJU0NOVU1CRVI9MRQAAABlbmNvZGVyPUxhdmY2MS43LjEwM//4eQgAETmMAAAAxA0=", "Only Way"),
        ] {
            let path = root.path().join("client-object");
            let bytes = STANDARD.decode(encoded).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            let mut placement = Placement::default();
            placement.complete_from_file(&path).await;
            assert_eq!(
                placement.relative_path(Some("Fixture Track"), &json!({"container":"flac"}), &"a".repeat(64)).unwrap(),
                format!("9Lana/2024 - {album}/1-02 - Fixture Track.flac")
            );
            let mut known = Placement { artist: Some("Canonical artist".into()), album: Some("Canonical album".into()), ..Placement::default() };
            known.complete_from_file(&path).await;
            assert_eq!(known.album.as_deref(), Some("Canonical album"));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    #[tokio::test]
    async fn missing_object_is_reassigned_when_metadata_improves() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::open(root.path(), 100, 0).await.unwrap();
        let digest = "a".repeat(64);
        storage
            .register_path(
                Kind::Audio,
                &digest,
                "Unknown artist/Unknown album/Track.mp3",
            )
            .await
            .unwrap();
        storage
            .register_path(Kind::Audio, &digest, "K_DA/Album/Track.mp3")
            .await
            .unwrap();
        assert_eq!(
            storage.object_path("audio", &digest).await.unwrap(),
            root.path().join("K_DA").join("Album").join("Track.mp3")
        );
        for name in ["audio", "artwork", "incoming", "quarantine"] {
            assert!(!root.path().join(name).exists(), "{name}");
        }
    }

    #[tokio::test]
    async fn named_object_survives_restart_and_collision() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::write(&source, b"abc").unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut storage = Storage::open(root.path(), 100, 0).await.unwrap();
        storage
            .register_path(Kind::Audio, digest, "Artist/Album/Track.mp3")
            .await
            .unwrap();
        storage.stage(Kind::Audio, &source, digest).await.unwrap();
        storage
            .register_path(Kind::Audio, &"a".repeat(64), "Artist/Album/Track.mp3")
            .await
            .unwrap();
        assert_ne!(
            storage.object_path("audio", digest).await.unwrap(),
            storage.object_path("audio", &"a".repeat(64)).await.unwrap()
        );
        storage.close().await;
        let storage = Storage::open(root.path(), 100, 0).await.unwrap();
        assert_eq!(
            std::fs::read(storage.object_path("audio", digest).await.unwrap()).unwrap(),
            b"abc"
        );
        assert!(resolve(root.path(), "../Album/Track.mp3").is_err());
    }
}
