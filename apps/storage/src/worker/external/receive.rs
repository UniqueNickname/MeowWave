//! Owner-side validation and publication of a ticketed download.
use super::*;
use meowwave_native_music::{source_statistics::StorageProgressStage as Stage, MusicProvider};

impl Storage {
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn receive_download(
        &self,
        client: &Client,
        credentials: &Credentials,
        lease: &Lease<'_>,
        claim: &OwnerClaim,
        digest: &str,
        size: u64,
        duration: i64,
        source_id: &str,
        body: Body,
    ) -> std::result::Result<(), Failure> {
        let target: Target = post(client, credentials, "describe", lease)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        if !matches!(target.kind.as_str(), "audio" | "resolve") {
            return Err(Failure::InvalidMedia);
        }
        let source = target
            .sources
            .iter()
            .find(|source| source.id == source_id)
            .ok_or(Failure::InvalidMedia)?;
        let expected = if let Some(selected) = target.manual_youtube_id.as_deref() {
            if source.provider != "youtube" || source.external_key != selected {
                return Err(Failure::InvalidMedia);
            }
            if target.manual_ignore_duration {
                source.observed_duration_ms
            } else {
                target.duration_ms.or(source.observed_duration_ms)
            }
        } else {
            target.duration_ms.or(source.observed_duration_ms)
        }
        .and_then(|value| u64::try_from(value).ok())
        .ok_or(Failure::InvalidMedia)?;
        if !duration_matches(expected, duration as u64) {
            return Err(Failure::InvalidMedia);
        }
        if let Some(cache) = claim.cache_policy.as_ref() {
            let cache_incoming = if target.cache_policy.is_some() {
                size
            } else {
                0
            };
            self.trim_cache(
                client,
                credentials,
                cache,
                claim.disk_budget_bytes,
                cache_incoming,
                size,
                target.cache_policy.as_ref().map(|_| digest),
            )
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        }
        let used: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(size_bytes),0) FROM staged_objects
             WHERE state<>'missing' AND NOT (kind='audio' AND digest=?)",
        )
        .bind(digest)
        .fetch_one(&self.database)
        .await
        .map_err(|error| Failure::classify(&error))?;
        let budget = self.budget.min(claim.disk_budget_bytes).saturating_sub(
            u64::try_from(used)
                .map_err(|_| Failure::DatabaseError)?
                .saturating_add(
                    self.cache_bytes()
                        .await
                        .map_err(|error| Failure::classify(error.as_ref()))?,
                ),
        );
        let available = fs2::available_space(&self.root)
            .map_err(Failure::io)?
            .saturating_sub(self.reserve)
            / 2;
        if size > budget.min(available) {
            return Err(Failure::DiskFull);
        }
        let directory = tempfile::tempdir_in(self.root.join("temporary")).map_err(Failure::io)?;
        let path = directory.path().join("worker-object");
        let provider = MusicProvider::from_name(&source.provider);
        if let Some(provider) = provider {
            super::super::progress::report(
                Some((client, credentials, lease)),
                provider,
                Stage::Transferring,
                None,
            )
            .await;
        }
        receive(body, &path, digest, size).await?;
        if let Some(provider) = provider {
            super::super::progress::report(
                Some((client, credentials, lease)),
                provider,
                Stage::Verifying,
                Some(size),
            )
            .await;
        }
        let media = media::audio(&path, source.id.clone(), Some(expected as i64))
            .await
            .map_err(|error| Failure::media(error.as_ref()))?;
        crate::worker::quality::accept(target.quality_baseline.as_ref(), digest, &media)?;
        post::<Value>(client, credentials, "renew", lease)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        if let Some(cache) = target.cache_policy.as_ref() {
            self.persist_cache(
                client,
                credentials,
                cache,
                claim.disk_budget_bytes,
                &path,
                digest,
                size,
            )
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        } else {
            let relative = target
                .placement
                .relative_path(target.title.as_deref(), &media, digest)
                .map_err(|error| Failure::media(error.as_ref()))?;
            self.persist_object(
                Kind::Audio,
                &relative,
                &path,
                digest,
                size,
                claim.disk_budget_bytes,
            )
            .await?;
        }
        let payload = json!({
            "lease": lease,
            "digest": digest,
            "size_bytes": size,
            "provenance": format!("configured authorized library; provider={}", source.provider),
            "media": media,
        });
        if post::<Value>(client, credentials, "complete", &payload)
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_millis(250)).await;
            post::<Value>(client, credentials, "complete", &payload)
                .await
                .map_err(|error| Failure::classify(error.as_ref()))?;
        }
        Ok(())
    }
}
