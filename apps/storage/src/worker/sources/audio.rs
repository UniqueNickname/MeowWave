//! One acquisition path for known and independently matched descriptors.
use std::{
    collections::HashSet,
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use meowwave_native_music::{
    provider_registry::{
        central::{SourceOperation, SourceSnapshot},
        Capability, Platform,
    },
    source_resolution::{
        descriptor_provider, new_source, search_query, storage_search_plan, ObservedCandidates,
        SearchPlan, CANDIDATES_PER_QUERY, STORAGE_DESCRIPTOR_LIMIT,
    },
    source_statistics::StorageOutcome,
    ExternalTrack, MusicError, MusicProvider,
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::OwnedSemaphorePermit;

use super::{
    super::{
        post,
        source_statistics::{from_music, Samples},
    },
    media, verified_bytes, Acquired, Failure, SearchContext, Storage, Target,
};

struct Cancel(Arc<AtomicBool>);

impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Attempts {
    invalid_media: bool,
    no_better: bool,
    network: bool,
    auth: bool,
}

impl Attempts {
    fn retry(&mut self, failure: Failure) -> Result<(), Failure> {
        match failure {
            Failure::InvalidMedia => self.invalid_media = true,
            Failure::NoBetterQuality => self.no_better = true,
            Failure::Network => self.network = true,
            Failure::AuthRequired => self.auth = true,
            Failure::SourceUnavailable => {}
            other => return Err(other),
        }
        Ok(())
    }

    fn failure(&self) -> Failure {
        if self.auth {
            Failure::AuthRequired
        } else if self.network {
            Failure::Network
        } else if self.no_better {
            Failure::NoBetterQuality
        } else if self.invalid_media {
            Failure::InvalidMedia
        } else {
            Failure::SourceUnavailable
        }
    }
}

fn provider_failure(error: MusicError) -> Failure {
    match error {
        MusicError::ProviderTimeout | MusicError::DiscoveryBusy => Failure::Network,
        MusicError::ProviderAuthenticationRequired | MusicError::AuthRequired => {
            Failure::AuthRequired
        }
        _ => Failure::SourceUnavailable,
    }
}

struct Download<'a> {
    storage: &'a Storage,
    target: &'a Target,
    budget: u64,
    writer: &'a Arc<OwnedSemaphorePermit>,
    samples: &'a mut Samples,
}

impl Download<'_> {
    async fn attempt(
        &mut self,
        provider: MusicProvider,
        key: &str,
        source_id: String,
        duration: Option<i64>,
        manual_ignore_duration: bool,
    ) -> Result<Acquired, Failure> {
        let started = Instant::now();
        let hint = search_query(
            self.target.search_artist.as_deref().unwrap_or(""),
            self.target.title.as_deref().unwrap_or(""),
        );
        let temporary = self.storage.root.join("temporary");
        let cancel = Cancel(Arc::new(AtomicBool::new(false)));
        let stopped = cancel.0.clone();
        let budget = self.budget;
        let key = key.to_owned();
        tempfile::tempdir_in(&temporary)
            .map_err(Failure::io)?
            .close()
            .map_err(Failure::io)?;
        // Native adapter work may outlive cancellation, so it retains a writer
        // permit until the adapter has stopped touching its temporary files.
        let writer = Arc::clone(self.writer);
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
                self.samples
                    .note(provider, StorageOutcome::LocalFailure, started);
                return Err(Failure::DiskFull);
            }
            (Err(error), false) => {
                self.samples.note(provider, from_music(error), started);
                return Err(provider_failure(error));
            }
        };
        let media =
            match media::manual_audio(&prepared.path, source_id, duration, manual_ignore_duration)
                .await
            {
                Ok(media) => media,
                Err(error) => {
                    let failure = Failure::media(error.as_ref());
                    self.samples.note(
                        provider,
                        if failure == Failure::InvalidMedia {
                            StorageOutcome::Mismatch
                        } else {
                            StorageOutcome::LocalFailure
                        },
                        started,
                    );
                    return Err(failure);
                }
            };
        let (digest, size) = match verified_bytes(&prepared.path, budget).await {
            Ok(value) => value,
            Err(error) => {
                self.samples
                    .note(provider, StorageOutcome::LocalFailure, started);
                return Err(error);
            }
        };
        self.samples
            .note(provider, StorageOutcome::Success, started);
        super::super::quality::accept(self.target.quality_baseline.as_ref(), &digest, &media)?;
        Ok(Acquired {
            path: prepared.path,
            digest,
            size,
            provenance: format!(
                "configured authorized library; provider={}",
                provider.as_str()
            ),
            media,
            _directory: prepared.directory,
        })
    }
}

#[derive(Deserialize)]
struct Registered {
    source_id: Option<String>,
}

async fn register(
    context: SearchContext<'_, '_>,
    candidate: &ExternalTrack,
    acquired: &mut Acquired,
) -> Result<bool, Failure> {
    let (client, credentials, lease) = context;
    let measured = acquired.media["duration_ms"]
        .as_i64()
        .ok_or(Failure::InvalidMedia)?;
    let result: Registered = post(
        client,
        credentials,
        "register-source",
        &json!({"lease": lease, "candidate": candidate, "measured_duration_ms": measured}),
    )
    .await
    .map_err(|error| Failure::classify(error.as_ref()))?;
    let Some(id) = result.source_id else {
        return Ok(false);
    };
    acquired.media["source_id"] = json!(id);
    Ok(true)
}

type Seen = HashSet<(&'static str, String)>;

fn candidates(
    plan: &SearchPlan,
    provider: MusicProvider,
    mut results: Vec<ExternalTrack>,
    observed: &mut ObservedCandidates,
    seen: &mut Seen,
) -> Vec<ExternalTrack> {
    observed.retain_new(&mut results);
    plan.sort_candidates(&mut results);
    results
        .into_iter()
        .filter(|candidate| candidate.provider == provider)
        .filter(|candidate| {
            descriptor_provider(candidate.provider.as_str(), &candidate.external_id).is_some()
                && plan.matches(candidate)
        })
        .filter(|candidate| new_source(seen, candidate))
        .take(CANDIDATES_PER_QUERY)
        .collect()
}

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
    let effective = storage
        .source_policy
        .descriptors
        .intersect(central, SourceOperation::Download);
    if let Some(selected) = target.manual_youtube_id.as_deref() {
        let provider = MusicProvider::Youtube;
        if !effective.enabled(provider) || !provider.valid_id(selected) {
            samples.note(provider, StorageOutcome::Disabled, Instant::now());
            return Err(Failure::SourceUnavailable);
        }
        let context = search.ok_or(Failure::Internal)?;
        let mut download = Download {
            storage,
            target,
            budget,
            writer,
            samples,
        };
        still_current().await?;
        let mut acquired = download
            .attempt(
                provider,
                selected,
                String::new(),
                target.duration_ms,
                target.manual_ignore_duration,
            )
            .await?;
        // The Server validates the explicit selection, not inferred metadata.
        let candidate = ExternalTrack {
            provider,
            external_id: selected.into(),
            title: target.title.clone().unwrap_or_default(),
            channel: None,
            artists: vec![],
            duration_ms: acquired.media["duration_ms"].as_u64(),
        };
        still_current().await?;
        if register(context, &candidate, &mut acquired).await? {
            return Ok(acquired);
        }
        return Err(Failure::InvalidMedia);
    }
    let mut attempts = Attempts::default();
    let mut seen = Seen::new();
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
    let mut download = Download {
        storage,
        target,
        budget,
        writer,
        samples,
    };
    for (source, provider) in sources.into_iter().take(STORAGE_DESCRIPTOR_LIMIT) {
        let Some(duration) = target
            .duration_ms
            .or(source.observed_duration_ms)
            .filter(|value| (1..=1_205_000).contains(value))
        else {
            download
                .samples
                .note(provider, StorageOutcome::Mismatch, Instant::now());
            attempts.invalid_media = true;
            continue;
        };
        // Cold Monochrome descriptors need to rediscover their adapter entry.
        if provider != MusicProvider::Monochrome {
            seen.insert((provider.as_str(), source.external_key.clone()));
        }
        still_current().await?;
        match download
            .attempt(
                provider,
                &source.external_key,
                source.id.clone(),
                Some(duration),
                false,
            )
            .await
        {
            Ok(acquired) => return Ok(acquired),
            Err(error) => attempts.retry(error)?,
        }
    }
    let Some(context) = search else {
        return Err(attempts.failure());
    };
    let Some(duration) = target.duration_ms.and_then(|ms| u64::try_from(ms).ok()) else {
        return Err(attempts.failure());
    };
    let Some(plan) = storage_search_plan(
        target.search_artist.as_deref().unwrap_or(""),
        target.title.as_deref().unwrap_or(""),
        duration,
        &target.search_artist_aliases,
    ) else {
        return Err(attempts.failure());
    };
    let plan = plan.with_provider_policy(&effective);
    let titles = plan.titles();
    let mut observed = ObservedCandidates::default();
    let mut discovered = 0;
    for (surface, query) in plan.queries() {
        let provider = surface.source();
        if !provider
            .definition()
            .supports(Platform::Storage, Capability::Search)
        {
            continue;
        }
        still_current().await?;
        let started = Instant::now();
        let cancel = Cancel(Arc::new(AtomicBool::new(false)));
        let stopped = cancel.0.clone();
        let surface = *surface;
        let query = query.clone();
        let titles = titles.clone();
        let results = tokio::task::spawn_blocking(move || {
            surface.search_for(&query, &titles, || !stopped.load(Ordering::Relaxed))
        })
        .await
        .map_err(|_| Failure::Internal)?;
        let results = match results {
            Ok(results) => results,
            Err(error) => {
                download.samples.note(provider, from_music(error), started);
                attempts.retry(provider_failure(error))?;
                continue;
            }
        };
        let found = candidates(&plan, provider, results, &mut observed, &mut seen);
        if found.is_empty() {
            download
                .samples
                .note(provider, StorageOutcome::Mismatch, started);
        }
        for candidate in found {
            if discovered >= STORAGE_DESCRIPTOR_LIMIT {
                return Err(attempts.failure());
            }
            discovered += 1;
            still_current().await?;
            match download
                .attempt(
                    provider,
                    &candidate.external_id,
                    String::new(),
                    Some(duration as i64),
                    false,
                )
                .await
            {
                Ok(mut acquired) => {
                    // Recheck the live lease after byte/duration validation.
                    still_current().await?;
                    if register(context, &candidate, &mut acquired).await? {
                        return Ok(acquired);
                    }
                    download
                        .samples
                        .note(provider, StorageOutcome::Mismatch, started);
                    attempts.invalid_media = true;
                }
                Err(error) => attempts.retry(error)?,
            }
        }
    }
    Err(attempts.failure())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, title: &str) -> ExternalTrack {
        ExternalTrack {
            provider: MusicProvider::Soundcloud,
            external_id: id.into(),
            title: title.into(),
            channel: None,
            artists: vec!["Synthetic Artist".into()],
            duration_ms: Some(180_000),
        }
    }

    #[test]
    fn search_admits_only_matched_new_descriptors_with_bounded_candidates() {
        let plan = storage_search_plan("Synthetic Artist", "Synthetic Song", 180_000, &[]).unwrap();
        let mut observed = ObservedCandidates::default();
        let mut seen = Seen::new();
        seen.insert(("soundcloud", "1".into()));
        let mut wrong_provider = track("44", "Synthetic Song");
        wrong_provider.provider = MusicProvider::Netease;
        let found = candidates(
            &plan,
            MusicProvider::Soundcloud,
            vec![
                track("1", "Synthetic Song"),
                track("2", "Synthetic Song (Remix)"),
                track("3", "Synthetic Song"),
                track("3", "Synthetic Song"),
                track("4", "Synthetic Song"),
                track("5", "Synthetic Song"),
                wrong_provider,
            ],
            &mut observed,
            &mut seen,
        );
        assert_eq!(found.len(), CANDIDATES_PER_QUERY);
        assert!(found
            .iter()
            .all(|track| ["3", "4", "5"].contains(&track.external_id.as_str())));
        assert!(found.iter().all(|track| plan.matches(track)));
    }
}
