//! Measurements only; reporting never affects the audio job's outcome.
use std::time::{Duration, Instant};

use meowwave_native_music::{
    source_statistics::{StorageOutcome, StorageSample, MAX_STORAGE_SAMPLE_MS},
    MusicError, MusicProvider,
};
use reqwest::Client;
use serde_json::{json, Value};

use super::{post, Credentials, Lease};

#[derive(Default)]
pub(super) struct Samples(Vec<StorageSample>);

impl Samples {
    pub(super) fn note(
        &mut self,
        provider: MusicProvider,
        outcome: StorageOutcome,
        start: Instant,
    ) {
        let elapsed_ms = start
            .elapsed()
            .as_millis()
            .min(u128::from(MAX_STORAGE_SAMPLE_MS)) as u32;
        let sample = StorageSample {
            provider,
            outcome,
            elapsed_ms,
        };
        if let Some(existing) = self.0.iter_mut().find(|item| item.provider == provider) {
            *existing = sample;
        } else {
            self.0.push(sample);
        }
    }

    pub(super) fn summary(&self) -> String {
        if self.0.is_empty() {
            return "no compatible source descriptor was attempted".to_owned();
        }
        self.0
            .iter()
            .map(|sample| {
                format!(
                    "{}={} ({} ms)",
                    sample.provider.as_str(),
                    sample.outcome.as_str(),
                    sample.elapsed_ms
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(super) fn invalidate_success(&mut self) {
        for item in &mut self.0 {
            if item.outcome == StorageOutcome::Success {
                item.outcome = StorageOutcome::LocalFailure;
            }
        }
    }

    pub(super) async fn report(
        &self,
        client: &Client,
        credentials: &Credentials,
        lease: &Lease<'_>,
    ) {
        if self.0.is_empty() {
            return;
        }
        let request = json!({
            "generation": lease.generation, "job_id": lease.job_id,
            "fence": lease.fence, "samples": self.0,
        });
        // An older Server or an expired fence can omit telemetry. Neither
        // should change retries, lease ownership or actual Storage publication.
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            post::<Value>(client, credentials, "source-statistics", &request),
        )
        .await;
    }
}

pub(super) fn from_music(error: MusicError) -> StorageOutcome {
    match error {
        MusicError::ProviderTimeout => StorageOutcome::Timeout,
        MusicError::ProviderAuthenticationRequired | MusicError::AuthRequired => {
            StorageOutcome::Authentication
        }
        _ => StorageOutcome::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_descriptors_produce_one_sample_for_each_provider() {
        let mut samples = Samples::default();
        let now = Instant::now();
        samples.note(MusicProvider::Youtube, StorageOutcome::Mismatch, now);
        samples.note(MusicProvider::Youtube, StorageOutcome::Success, now);
        samples.note(MusicProvider::Soundcloud, StorageOutcome::Disabled, now);
        assert_eq!(samples.0.len(), 2);
        assert_eq!(samples.0[0].outcome, StorageOutcome::Success);
        samples.invalidate_success();
        assert_eq!(samples.0[0].outcome, StorageOutcome::LocalFailure);
        assert_eq!(samples.0[1].outcome, StorageOutcome::Disabled);
    }
}
