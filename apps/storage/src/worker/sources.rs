//! Resolve stable catalog identifiers directly through the native adapters.
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use meowwave_native_music::MusicProvider;
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use tempfile::TempDir;
use uuid::Uuid;

use super::{media, Target};
use crate::{hash_file, safe_metadata};

pub(super) enum Failure {
    RightsUnverified,
    SourceUnavailable,
    InvalidMedia,
}

impl Failure {
    pub(super) fn code(&self) -> &'static str {
        match self {
            Self::RightsUnverified => "RIGHTS_UNVERIFIED",
            Self::SourceUnavailable => "SOURCE_UNAVAILABLE",
            Self::InvalidMedia => "INVALID_MEDIA",
        }
    }

    pub(super) fn retryable(&self) -> bool {
        matches!(self, Self::SourceUnavailable)
    }
}

pub(super) struct Acquired {
    pub(super) path: PathBuf,
    pub(super) digest: String,
    pub(super) size: u64,
    pub(super) provenance: String,
    pub(super) media: Value,
    _directory: TempDir,
}

fn permission_name(artwork: bool) -> &'static str {
    if artwork {
        "MEOWWAVE_STORAGE_ARTWORK_PERMISSION"
    } else {
        "MEOWWAVE_STORAGE_PERMISSION"
    }
}

fn permission(artwork: bool) -> Option<String> {
    let value = std::env::var(permission_name(artwork)).ok()?;
    validate_permission(&value)
}

fn validate_permission(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.len() <= 400 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

pub(super) fn warn_missing_permissions() {
    for artwork in [false, true] {
        if permission(artwork).is_none() {
            eprintln!(
                "Storage acquisition unavailable: {} is missing or invalid; configure a documented permission basis and restart Storage",
                permission_name(artwork)
            );
        }
    }
}

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn audio(root: &Path, target: &Target, permission: &str) -> Result<Acquired, Failure> {
    let mut invalid_media = false;
    for source in target.sources.iter().take(8) {
        let Some(provider) = MusicProvider::from_name(&source.provider) else {
            continue;
        };
        if !provider.valid_id(&source.external_key) {
            continue;
        }
        let Some(duration) = target
            .duration_ms
            .or(source.observed_duration_ms)
            .filter(|value| (1..=1_205_000).contains(value))
        else {
            invalid_media = true;
            continue;
        };
        let key = source.external_key.clone();
        let title = target.title.clone().unwrap_or_default();
        let temporary = root.join("temporary");
        let cancel = Cancel(Arc::new(AtomicBool::new(false)));
        let stopped = cancel.0.clone();
        let prepared = tokio::task::spawn_blocking(move || {
            provider.prepare_download(&key, &title, &temporary, |_| {
                !stopped.load(Ordering::Relaxed)
            })
        })
        .await;
        let Ok(Ok(prepared)) = prepared else {
            continue;
        };
        let media = match media::audio(&prepared.path, source.id.clone(), Some(duration)).await {
            Ok(media) => media,
            Err(_) => {
                invalid_media = true;
                continue;
            }
        };
        let (digest, size) = verified_bytes(&prepared.path, 40 * 1024 * 1024)?;
        return Ok(Acquired {
            path: prepared.path,
            digest,
            size,
            provenance: format!(
                "operator-declared: {permission}; provider={}",
                source.provider
            ),
            media,
            _directory: prepared.directory,
        });
    }
    Err(if invalid_media {
        Failure::InvalidMedia
    } else {
        Failure::SourceUnavailable
    })
}

fn verified_bytes(path: &Path, limit: u64) -> Result<(String, u64), Failure> {
    let metadata = safe_metadata(path).map_err(|_| Failure::InvalidMedia)?;
    if !metadata.is_file() || !(1..=limit).contains(&metadata.len()) {
        return Err(Failure::InvalidMedia);
    }
    let mut file = File::open(path).map_err(|_| Failure::InvalidMedia)?;
    let (digest, size) = hash_file(&mut file).map_err(|_| Failure::InvalidMedia)?;
    if size != metadata.len() {
        return Err(Failure::InvalidMedia);
    }
    Ok((digest, size))
}

fn trusted_artwork_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host == "coverartarchive.org" || host == "archive.org" || host.ends_with(".archive.org")
        })
}

async fn artwork(root: &Path, target: &Target, permission: &str) -> Result<Acquired, Failure> {
    const LIMIT: u64 = 8 * 1024 * 1024;
    let client = Client::builder()
        .no_proxy()
        .https_only(true)
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(20))
        .user_agent("MeowWave/0.1")
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5 && trusted_artwork_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.error("unapproved artwork redirect")
            }
        }))
        .build()
        .map_err(|_| Failure::SourceUnavailable)?;
    for (kind, id) in [
        ("release", target.release_mbid.as_deref()),
        ("release-group", target.release_group_mbid.as_deref()),
    ] {
        let Some(id) = id.and_then(|id| Uuid::parse_str(id).ok()) else {
            continue;
        };
        let mut response = client
            .get(format!("https://coverartarchive.org/{kind}/{id}/front"))
            .send()
            .await
            .map_err(|_| Failure::SourceUnavailable)?;
        if response.status() == StatusCode::NOT_FOUND {
            continue;
        }
        if !response.status().is_success()
            || response.content_length().is_some_and(|size| size > LIMIT)
        {
            return Err(Failure::SourceUnavailable);
        }
        let directory =
            tempfile::tempdir_in(root.join("temporary")).map_err(|_| Failure::SourceUnavailable)?;
        let path = directory.path().join("cover");
        let mut file = File::create(&path).map_err(|_| Failure::SourceUnavailable)?;
        let mut size = 0_u64;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| Failure::SourceUnavailable)?
        {
            size = size.saturating_add(chunk.len() as u64);
            if size > LIMIT {
                return Err(Failure::InvalidMedia);
            }
            file.write_all(&chunk)
                .map_err(|_| Failure::SourceUnavailable)?;
        }
        file.flush().map_err(|_| Failure::SourceUnavailable)?;
        drop(file);
        let media = media::artwork(&path).map_err(|_| Failure::InvalidMedia)?;
        let (digest, size) = verified_bytes(&path, LIMIT)?;
        return Ok(Acquired {
            path,
            digest,
            size,
            provenance: format!("operator-declared: {permission}; Cover Art Archive {kind}/{id}"),
            media,
            _directory: directory,
        });
    }
    Err(Failure::SourceUnavailable)
}

pub(super) async fn acquire(root: &Path, target: &Target) -> Result<Acquired, Failure> {
    let is_artwork = target.kind == "artwork";
    let permission = permission(is_artwork).ok_or(Failure::RightsUnverified)?;
    if is_artwork {
        artwork(root, target, &permission).await
    } else {
        audio(root, target, &permission).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_requires_nonempty_bounded_text() {
        assert_eq!(permission_name(false), "MEOWWAVE_STORAGE_PERMISSION");
        assert_eq!(permission_name(true), "MEOWWAVE_STORAGE_ARTWORK_PERMISSION");
        assert_eq!(
            validate_permission("  documented basis  ").as_deref(),
            Some("documented basis")
        );
        assert!(validate_permission(" ").is_none());
        assert!(validate_permission("a\nb").is_none());
        assert!(validate_permission(&"a".repeat(401)).is_none());
    }

    #[test]
    fn bytes_are_bounded_and_hashed_without_a_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.mp3");
        std::fs::write(&path, b"abc").unwrap();
        let (digest, size) = verified_bytes(&path, 3).ok().unwrap();
        assert_eq!(size, 3);
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verified_bytes(&path, 2).is_err());
    }

    #[test]
    fn artwork_redirects_are_restricted() {
        for url in [
            "https://archive.org/a",
            "https://ia801.archive.org/a",
            "https://coverartarchive.org/release/a/front",
        ] {
            assert!(trusted_artwork_url(&Url::parse(url).unwrap()));
        }
        for url in [
            "http://archive.org/a",
            "https://archive.org.evil.test/a",
            "https://user@archive.org/a",
        ] {
            assert!(!trusted_artwork_url(&Url::parse(url).unwrap()));
        }
    }
}
