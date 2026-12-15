//! Human-readable storage paths, with digest identity kept in the registry.
use std::path::{Path, PathBuf};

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

fn forbidden(c: char) -> bool {
    c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
}

fn reserved(value: &str) -> bool {
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn internal_name(value: &str) -> bool {
    [
        "audio",
        "artwork",
        "temporary",
        "quarantine",
        "incoming",
        "storage.sqlite",
        "storage.lock",
        "storage.sqlite-wal",
        "storage.sqlite-shm",
        "node-credential.json",
    ]
    .iter()
    .any(|name| value.eq_ignore_ascii_case(name))
}

fn component(value: &str, fallback: &str) -> String {
    let mut result = String::new();
    let mut units = 0;
    for c in value.trim().chars() {
        let c = if forbidden(c) { '_' } else { c };
        units += c.len_utf16();
        if units > 64 {
            break;
        }
        result.push(c);
    }
    let value = result.trim_matches([' ', '.']);
    if value.is_empty() {
        fallback.to_owned()
    } else if reserved(value) || internal_name(value) {
        format!("_{value}")
    } else {
        value.to_owned()
    }
}

impl Placement {
    fn artist_dir(&self) -> String {
        component(self.artist.as_deref().unwrap_or_default(), "Unknown artist")
    }

    fn album_dir(&self) -> String {
        let album = component(self.album.as_deref().unwrap_or_default(), "Unknown album");
        match self
            .release_date
            .as_deref()
            .and_then(|date| date.get(..4))
            .filter(|year| year.bytes().all(|b| b.is_ascii_digit()))
        {
            Some(year) => format!("{year} - {album}"),
            None => album,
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
        let artist = self.artist_dir();
        let album = self.album_dir();
        let filename = if media["kind"] == "artwork" {
            format!("cover.{}", artwork_extension(media)?)
        } else {
            let extension = media["container"]
                .as_str()
                .filter(|ext| matches!(*ext, "m4a" | "mp3" | "flac" | "wav" | "aac" | "ogg"))
                .ok_or("invalid container")?;
            let title = component(title.unwrap_or_default(), &digest[..12]);
            let stem = match self.track.filter(|n| (1..=99999).contains(n)) {
                Some(track) => {
                    let disc = self.disc.filter(|n| (1..=99999).contains(n)).unwrap_or(1);
                    format!("{disc}-{track:02} - {title}")
                }
                None => title,
            };
            format!("{stem}.{extension}")
        };
        Ok(format!("{artist}/{album}/{filename}"))
    }

    pub(crate) fn artist_path(&self, media: &Value) -> Result<String> {
        Ok(format!(
            "{}/artist.{}",
            self.artist_dir(),
            artwork_extension(media)?
        ))
    }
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
        || internal_name(parts[0])
        || parts.iter().any(|part| {
            part.is_empty()
                || *part == "."
                || *part == ".."
                || part.ends_with([' ', '.'])
                || part.encode_utf16().count() > 200
                || part.chars().any(forbidden)
                || reserved(part)
        })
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
            let (stem, extension) = relative.rsplit_once('.').ok_or("missing extension")?;
            format!("{stem} [{digest}].{extension}")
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
        assert_eq!(component("CON", "fallback"), "_CON");
        assert_eq!(component("..", "fallback"), "fallback");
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
