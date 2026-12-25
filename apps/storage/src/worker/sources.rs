//! Resolve stable catalog identifiers directly through the native adapters.
use std::{
    fs::File,
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};
use meowwave_native_music::{
    source_resolution::{descriptor_provider, search_query, STORAGE_DESCRIPTOR_LIMIT},
    source_statistics::StorageOutcome,
    MusicError, MusicProvider,
};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

use super::{
    failure::Failure,
    media,
    source_statistics::{from_music, Samples},
    Target,
};
use crate::{hash_file_async, safe_metadata, Storage};

pub(super) mod local_artwork;

pub(super) struct Acquired {
    pub(super) path: PathBuf,
    pub(super) digest: String,
    pub(super) size: u64,
    pub(super) provenance: String,
    pub(super) media: Value,
    _directory: TempDir,
}

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

async fn audio<F: Future<Output = Result<(), Failure>> + Send>(
    storage: &Storage,
    target: &Target,
    budget: u64,
    writer: &Arc<OwnedSemaphorePermit>,
    samples: &mut Samples,
    central: &SourceSnapshot,
    still_current: impl Fn() -> F + Send,
) -> Result<Acquired, Failure> {
    let effective = storage
        .source_policy
        .descriptors
        .intersect(central, SourceOperation::Download);
    let mut invalid_media = false;
    let mut network_failure = false;
    let mut auth_required = false;
    let mut sources: Vec<_> = target
        .sources
        .iter()
        .filter_map(|source| {
            if let Some(provider) = descriptor_provider(&source.provider, &source.external_key) {
                if !effective.enabled(provider) {
                    samples.note(provider, StorageOutcome::Disabled, Instant::now());
                    return None;
                }
                return Some((source, provider));
            }
            if let Some(provider) = MusicProvider::from_name(&source.provider) {
                samples.note(provider, StorageOutcome::Unsupported, Instant::now());
            }
            None
        })
        .collect();
    effective.order(&mut sources, |(_, provider)| *provider);
    for (source, provider) in sources.into_iter().take(STORAGE_DESCRIPTOR_LIMIT) {
        let started = Instant::now();
        let Some(duration) = target
            .duration_ms
            .or(source.observed_duration_ms)
            .filter(|value| (1..=1_205_000).contains(value))
        else {
            samples.note(provider, StorageOutcome::Mismatch, started);
            invalid_media = true;
            continue;
        };
        // A previous adapter may have failed after the admin changed its
        // policy. Fence the next external operation before it starts.
        still_current().await?;
        let key = source.external_key.clone();
        // Flacora keeps no search cache on Storage: an "artist title" hint
        // lets a cold node rediscover the catalog entry before downloading
        // the exact descriptor ID. Other adapters ignore the hint.
        let hint = search_query(
            target.placement.artist.as_deref().unwrap_or(""),
            target.title.as_deref().unwrap_or(""),
        );
        let temporary = storage.root.join("temporary");
        let cancel = Cancel(Arc::new(AtomicBool::new(false)));
        let stopped = cancel.0.clone();
        // Detect a local staging failure before the coarse provider API.
        tempfile::tempdir_in(&temporary)
            .map_err(Failure::io)?
            .close()
            .map_err(Failure::io)?;
        // Cancellation asks the native downloader to stop. Hold the same
        // writer permit until its temporary-file activity actually ends.
        let writer = Arc::clone(writer);
        let prepared = tokio::task::spawn_blocking(move || {
            let _writer = writer;
            let exceeded = AtomicBool::new(false);
            let result = provider.prepare_exact_download(&key, &hint, &temporary, |bytes| {
                if bytes > budget {
                    exceeded.store(true, Ordering::Relaxed);
                    return false;
                }
                !stopped.load(Ordering::Relaxed)
            });
            (result, exceeded.load(Ordering::Relaxed))
        })
        .await
        .map_err(|_| Failure::Internal)?;
        let prepared = match prepared {
            (Ok(prepared), _) => prepared,
            (Err(_), true) => {
                samples.note(provider, StorageOutcome::LocalFailure, started);
                return Err(Failure::DiskFull);
            }
            (Err(error), false) => {
                network_failure |= matches!(
                    error,
                    MusicError::ProviderTimeout | MusicError::DiscoveryBusy
                );
                auth_required |= matches!(
                    error,
                    MusicError::ProviderAuthenticationRequired | MusicError::AuthRequired
                );
                samples.note(provider, from_music(error), started);
                continue;
            }
        };
        let media = match media::audio(&prepared.path, source.id.clone(), Some(duration)).await {
            Ok(media) => media,
            Err(error) => {
                let failure = Failure::media(error.as_ref());
                if failure != Failure::InvalidMedia {
                    samples.note(provider, StorageOutcome::LocalFailure, started);
                    return Err(failure);
                }
                samples.note(provider, StorageOutcome::Mismatch, started);
                invalid_media = true;
                continue;
            }
        };
        let (digest, size) = match verified_bytes(&prepared.path, budget).await {
            Ok(value) => value,
            Err(error) => {
                samples.note(provider, StorageOutcome::LocalFailure, started);
                return Err(error);
            }
        };
        samples.note(provider, StorageOutcome::Success, started);
        return Ok(Acquired {
            path: prepared.path,
            digest,
            size,
            provenance: format!(
                "configured authorized library; provider={}",
                source.provider
            ),
            media,
            _directory: prepared.directory,
        });
    }
    Err(if auth_required {
        Failure::AuthRequired
    } else if network_failure {
        Failure::Network
    } else if invalid_media {
        Failure::InvalidMedia
    } else {
        Failure::SourceUnavailable
    })
}

async fn verified_bytes(path: &Path, limit: u64) -> Result<(String, u64), Failure> {
    let metadata = safe_metadata(path).map_err(Failure::io)?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(Failure::InvalidMedia);
    }
    if metadata.len() > limit {
        return Err(Failure::DiskFull);
    }
    let mut file = tokio::fs::File::open(path).await.map_err(Failure::io)?;
    let (digest, size) = hash_file_async(&mut file).await.map_err(Failure::io)?;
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

async fn artwork(root: &Path, target: &Target, budget: u64) -> Result<Acquired, Failure> {
    let limit = budget.min(8 * 1024 * 1024);
    if limit == 0 {
        return Err(Failure::DiskFull);
    }
    if let Some(image) = super::artwork::known_album(target, limit as usize).await {
        match local_artwork::from_bytes(root, &image, limit).await {
            Ok(acquired) => return Ok(acquired),
            Err(Failure::InvalidMedia) => {}
            Err(error) => return Err(error),
        }
    }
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
        .map_err(|_| Failure::Internal)?;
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
            .map_err(|_| Failure::Network)?;
        if response.status() == StatusCode::NOT_FOUND {
            continue;
        }
        if !response.status().is_success() {
            return Err(Failure::SourceUnavailable);
        }
        if response.content_length().is_some_and(|size| size > limit) {
            return Err(if limit < 8 * 1024 * 1024 {
                Failure::DiskFull
            } else {
                Failure::InvalidMedia
            });
        }
        let directory = tempfile::tempdir_in(root.join("temporary")).map_err(Failure::io)?;
        let path = directory.path().join("cover");
        let mut file = File::create(&path).map_err(Failure::io)?;
        let mut size = 0_u64;
        while let Some(chunk) = response.chunk().await.map_err(|_| Failure::Network)? {
            size = size.saturating_add(chunk.len() as u64);
            if size > limit {
                return Err(if limit < 8 * 1024 * 1024 {
                    Failure::DiskFull
                } else {
                    Failure::InvalidMedia
                });
            }
            file.write_all(&chunk).map_err(Failure::io)?;
        }
        file.flush().map_err(Failure::io)?;
        drop(file);
        let media = media::artwork(&path).map_err(|error| Failure::media(error.as_ref()))?;
        let (digest, size) = verified_bytes(&path, limit).await?;
        return Ok(Acquired {
            path,
            digest,
            size,
            provenance: format!("configured authorized library; Cover Art Archive {kind}/{id}"),
            media,
            _directory: directory,
        });
    }
    Err(Failure::SourceUnavailable)
}

pub(super) async fn acquire<F: Future<Output = Result<(), Failure>> + Send>(
    storage: &Storage,
    target: &Target,
    budget: u64,
    writer: &Arc<OwnedSemaphorePermit>,
    samples: &mut Samples,
    central: &SourceSnapshot,
    still_current: impl Fn() -> F + Send,
) -> Result<Acquired, Failure> {
    if target.kind == "artwork" {
        if let Some(acquired) = local_artwork::existing(storage, &target.placement).await? {
            return Ok(acquired);
        }
        if !central.allows(SourceOperation::Artwork, SourceId::CoverArtArchive) {
            return Err(Failure::SourceUnavailable);
        }
        still_current().await?;
        artwork(&storage.root, target, budget).await
    } else {
        audio(
            storage,
            target,
            budget,
            writer,
            samples,
            central,
            still_current,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bytes_are_bounded_and_hashed_without_a_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.mp3");
        std::fs::write(&path, b"abc").unwrap();
        let (digest, size) = verified_bytes(&path, 3).await.ok().unwrap();
        assert_eq!(size, 3);
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verified_bytes(&path, 2).await.is_err());
    }

    #[tokio::test]
    async fn verifies_large_audio_within_actual_budget() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.flac");
        let size = 41 * 1024 * 1024;
        File::create(&path).unwrap().set_len(size).unwrap();
        assert_eq!(verified_bytes(&path, size).await.ok().unwrap().1, size);
        assert!(verified_bytes(&path, size - 1).await.is_err());
    }

    #[tokio::test]
    async fn desktop_only_source_does_not_start_storage_transfer() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::open(root.path(), 1024, 0).await.unwrap();
        let writer = Arc::new(storage.write_slot.clone().try_acquire_owned().unwrap());
        let target: Target = serde_json::from_value(serde_json::json!({
            "kind": "audio",
            "title": "Synthetic recording",
            "duration_ms": 1000,
            "sources": [{"id":"source","provider":"vk","external_key":"1_2","observed_duration_ms":1000}],
        }))
        .unwrap();
        let central = SourceSnapshot {
            version: 1,
            rules: vec![
                meowwave_native_music::provider_registry::central::SourceRule {
                    operation: SourceOperation::Download,
                    source: SourceId::VkMusic,
                    enabled: true,
                    priority: 0,
                },
            ],
        };
        let result = acquire(
            &storage,
            &target,
            1024,
            &writer,
            &mut Samples::default(),
            &central,
            || async { Ok(()) },
        )
        .await;
        assert!(matches!(result, Err(Failure::SourceUnavailable)));
        assert_eq!(
            std::fs::read_dir(root.path().join("temporary"))
                .unwrap()
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn missing_server_policy_does_not_start_new_audio_transfers() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::open(root.path(), 1024, 0).await.unwrap();
        let writer = Arc::new(storage.write_slot.clone().try_acquire_owned().unwrap());
        let target: Target = serde_json::from_value(serde_json::json!({
            "kind": "audio", "title": "Synthetic recording", "duration_ms": 1000,
            "sources": [{"id":"bc","provider":"bandcamp","external_key":"42:artist/song","observed_duration_ms":1000},
                        {"id":"source","provider":"youtube","external_key":"abcdefghijk","observed_duration_ms":1000}],
        })).unwrap();
        let result = acquire(
            &storage,
            &target,
            1024,
            &writer,
            &mut Samples::default(),
            &SourceSnapshot::unavailable(),
            || async { panic!("a denied plan must not dispatch any source") },
        )
        .await;
        assert!(matches!(result, Err(Failure::SourceUnavailable)));
        assert_eq!(
            std::fs::read_dir(root.path().join("temporary"))
                .unwrap()
                .count(),
            0
        );
    }

    #[tokio::test]
    async fn a_revoked_lease_stops_a_previously_admitted_source_before_staging() {
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::open(root.path(), 1024, 0).await.unwrap();
        let writer = Arc::new(storage.write_slot.clone().try_acquire_owned().unwrap());
        let target: Target = serde_json::from_value(serde_json::json!({
            "kind": "audio", "title": "Synthetic recording", "duration_ms": 1000,
            "sources": [{"id":"source","provider":"youtube","external_key":"abcdefghijk","observed_duration_ms":1000}],
        })).unwrap();
        let policy = SourceSnapshot {
            version: 1,
            rules: vec![
                meowwave_native_music::provider_registry::central::SourceRule {
                    operation: SourceOperation::Download,
                    source: SourceId::Youtube,
                    enabled: true,
                    priority: 0,
                },
            ],
        };
        // Use a deterministic staging error if the fence is bypassed; no
        // network request is needed to observe the dispatch boundary.
        let temporary = root.path().join("temporary");
        std::fs::remove_dir(&temporary).unwrap();
        let attempts = std::sync::atomic::AtomicUsize::new(0);
        let result = acquire(
            &storage,
            &target,
            1024,
            &writer,
            &mut Samples::default(),
            &policy,
            || async {
                attempts.fetch_add(1, Ordering::Relaxed);
                Err(Failure::Network)
            },
        )
        .await;
        assert!(matches!(result, Err(Failure::Network)));
        assert_eq!(attempts.load(Ordering::Relaxed), 1);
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
