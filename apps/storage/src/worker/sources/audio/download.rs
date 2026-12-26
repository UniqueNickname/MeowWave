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
        let mut pending = tokio::task::spawn_blocking(move || {
            let _writer = writer;
            let exceeded = AtomicBool::new(false);
            let result = provider.prepare_exact_download(&key, &hint, &temporary, |bytes| {
                progress_bytes.store(bytes, Ordering::Relaxed);
                if bytes > budget {
                    exceeded.store(true, Ordering::Relaxed);
                    return false;
                }
                !stopped.load(Ordering::Relaxed)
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
                return Err(provider_failure(error));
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
