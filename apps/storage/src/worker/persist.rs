use super::*;

impl Storage {
    pub(super) async fn persist_acquired(
        &self,
        kind: Kind,
        target: &Target,
        placement: &crate::layout::Placement,
        acquired: &sources::Acquired,
        budget: u64,
    ) -> std::result::Result<(), Failure> {
        let relative = placement
            .relative_path(target.title.as_deref(), &acquired.media, &acquired.digest)
            .map_err(|error| Failure::media(error.as_ref()))?;
        self.persist_object(
            kind,
            &relative,
            &acquired.path,
            &acquired.digest,
            acquired.size,
            budget,
        )
        .await
    }

    pub(super) async fn persist_object(
        &self,
        kind: Kind,
        relative: &str,
        path: &std::path::Path,
        digest: &str,
        size: u64,
        budget: u64,
    ) -> std::result::Result<(), Failure> {
        self.register_path(kind, digest, relative)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        self.quarantine_corrupt(kind, digest, size)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        self.stage_with_budget(kind, path, digest, budget)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))
    }
}

impl Storage {
    /// Promotion reads and independently verifies the existing cache bytes,
    /// then adds a permanent hard link (copy only if the filesystem requires
    /// it). Cache remains intact until normal eviction; no provider call.
    pub(super) async fn promote_online_cache(
        &self,
        client: &Client,
        credentials: &Credentials,
        lease: &Lease<'_>,
        target: &Target,
        candidate: &crate::online_cache::Promotion,
        budget: u64,
    ) -> std::result::Result<(), Failure> {
        let provider = target
            .sources
            .iter()
            .find(|source| source.id == candidate.source_id)
            .map(|source| source.provider.as_str())
            .unwrap_or("cached");
        let path = self
            .cache_read_path(&candidate.digest, candidate.size_bytes)
            .await;
        let path = match path {
            Ok(path)
                if Self::inspect_object(&path, &candidate.digest, candidate.size_bytes)
                    .await
                    .is_ok_and(|state| state == "verified_bytes") =>
            {
                path
            }
            _ => {
                self.invalidate_cache(client, credentials, &candidate.digest)
                    .await
                    .map_err(|error| Failure::classify(error.as_ref()))?;
                return Err(Failure::SourceUnavailable);
            }
        };
        let duration = target.duration_ms.or(Some(candidate.duration_ms));
        let media = media::audio(&path, candidate.source_id.clone(), duration)
            .await
            .map_err(|error| Failure::media(error.as_ref()))?;
        let relative = target
            .placement
            .relative_path(target.title.as_deref(), &media, &candidate.digest)
            .map_err(|error| Failure::media(error.as_ref()))?;
        post::<Value>(client, credentials, "renew", lease)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        self.register_path(Kind::Audio, &candidate.digest, &relative)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        self.quarantine_corrupt(Kind::Audio, &candidate.digest, candidate.size_bytes)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        self.promote_cache_file(&path, &candidate.digest, candidate.size_bytes, budget)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        let payload = json!({"lease":lease,"digest":candidate.digest,"size_bytes":candidate.size_bytes,
            "provenance":format!("configured authorized library; provider={provider}"),"media":media});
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
