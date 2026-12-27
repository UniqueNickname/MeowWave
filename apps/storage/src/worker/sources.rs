//! Acquire registered descriptors or freshly matched audio through native adapters.
use std::{
    fs::File,
    future::Future,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use tempfile::TempDir;
use tokio::sync::OwnedSemaphorePermit;
use uuid::Uuid;

use super::{failure::Failure, media, source_statistics::Samples, Credentials, Lease, Target};
use crate::{hash_file_async, safe_metadata, Storage};

mod audio;
pub(super) mod local_artwork;
mod trace;

pub(super) struct Acquired {
    pub(super) path: PathBuf,
    pub(super) digest: String,
    pub(super) size: u64,
    pub(super) provenance: String,
    pub(super) media: Value,
    _directory: TempDir,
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

pub(super) type SearchContext<'a, 'b> = (&'a Client, &'a Credentials, &'a Lease<'b>);

#[allow(clippy::too_many_arguments)]
pub(super) async fn acquire<F: Future<Output = Result<(), Failure>> + Send>(
    storage: &Storage,
    target: &Target,
    budget: u64,
    writer: &Arc<OwnedSemaphorePermit>,
    samples: &mut Samples,
    central: &SourceSnapshot,
    search: Option<SearchContext<'_, '_>>,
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
        let trace = trace::Trace::new(storage, target);
        trace.record("worker_acquisition_started", || {
            serde_json::json!({
                "job_id": search.map(|(_, _, lease)| lease.job_id),
                "fence": search.map(|(_, _, lease)| lease.fence),
                "kind": target.kind,
                "known_descriptors": target.sources.len(),
                "manual": target.manual_youtube_id.is_some(),
                "quality_upgrade": target.quality_baseline.is_some(),
            })
        });
        let result = audio::acquire(
            storage,
            target,
            budget,
            writer,
            samples,
            central,
            search,
            still_current,
            &trace,
        )
        .await;
        trace.record("worker_acquisition_finished", || {
            serde_json::json!({
                "accepted": result.is_ok(),
                "error_code": result.as_ref().err().map(|error| error.code()),
            })
        });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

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
            hitmos_mirrors: None,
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
            None,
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
            None,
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
            hitmos_mirrors: None,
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
            None,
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
