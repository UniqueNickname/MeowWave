//! A single verified native adapter attempt with bounded live telemetry.
use super::*;

impl Download<'_> {
    pub(super) async fn attempt(
        &mut self,
        context: Option<SearchContext<'_, '_>>,
        provider: MusicProvider,
        key: &str,
        source_id: String,
        duration: Option<i64>,
        manual_ignore_duration: bool,
    ) -> Result<Acquired, Failure> {
        self.trace.record("worker_download_attempt", || {
            json!({
                "provider": provider, "external_id": search_trace::source_id(provider, key),
                "expected_ms": duration, "manual_ignore_duration": manual_ignore_duration,
            })
        });
        let result = self
            .attempt_inner(
                context,
                provider,
                key,
                source_id,
                duration,
                manual_ignore_duration,
            )
            .await;
        self.trace.record("worker_download_outcome", || json!({
            "provider": provider, "external_id": search_trace::source_id(provider, key),
            "accepted": result.is_ok(), "error_code": result.as_ref().err().map(|error| error.code()),
        }));
        result
    }

    async fn attempt_inner(
        &mut self,
        context: Option<SearchContext<'_, '_>>,
        provider: MusicProvider,
        key: &str,
        source_id: String,
        duration: Option<i64>,
        manual_ignore_duration: bool,
    ) -> Result<Acquired, Failure> {
        use crate::worker::progress;
        use meowwave_native_music::source_statistics::StorageProgressStage as Stage;
        use std::{sync::atomic::AtomicU64, time::Duration};
        progress::report(context, provider, Stage::Downloading, None).await;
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
        let downloaded = Arc::new(AtomicU64::new(0));
        let progress_bytes = Arc::clone(&downloaded);
        let trace = self.trace.clone();
        let mut pending = tokio::task::spawn_blocking(move || {
            let _writer = writer;
            let exceeded = AtomicBool::new(false);
            let result = trace.scoped(|| {
                provider.prepare_exact_download(&key, &hint, &temporary, |bytes| {
                    progress_bytes.store(bytes, Ordering::Relaxed);
                    if bytes > budget {
                        exceeded.store(true, Ordering::Relaxed);
                        return false;
                    }
                    !stopped.load(Ordering::Relaxed)
                })
            });
            (result, exceeded.load(Ordering::Relaxed))
        });
        let prepared = loop {
            tokio::select! {
                result=&mut pending => break result.map_err(|_| Failure::Internal)?,
                _=tokio::time::sleep(Duration::from_secs(2)) => {
                    let bytes=downloaded.load(Ordering::Relaxed);
                    progress::report(context,provider,Stage::Downloading,(bytes>0).then_some(bytes)).await;
                }
            }
        };
        let prepared = match prepared {
            (Ok(prepared), _) => prepared,
            (Err(_), true) => {
                self.samples
                    .note(provider, StorageOutcome::LocalFailure, started);
                return Err(Failure::DiskFull);
            }
            (Err(error), false) => {
                self.samples.note(provider, from_music(error), started);
                return Err(provider_failure(provider, error));
            }
        };
        progress::report(
            context,
            provider,
            Stage::Verifying,
            crate::safe_metadata(&prepared.path).ok().map(|m| m.len()),
        )
        .await;
        let media =
            match media::manual_audio(
                &prepared.path,
                source_id,
                duration,
                manual_ignore_duration,
                |measured_ms, accepted| {
                    self.trace.record("worker_duration_check", || json!({
                    "provider": provider, "expected_ms": duration, "measured_ms": measured_ms,
                    "accepted": accepted, "ignored": manual_ignore_duration,
                }));
                },
            )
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
        self.trace.record("worker_media_verified", || json!({
            "provider": provider, "size_bytes": size, "duration_ms": media["duration_ms"],
            "container": media["container"], "codec": media["codec"], "bitrate": media["bitrate"],
            "stream_bitrate": media["stream_bitrate"], "sample_rate": media["sample_rate"],
            "bit_depth": media["bit_depth"],
        }));
        crate::worker::quality::accept(self.target.quality_baseline.as_ref(), &digest, &media)?;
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
