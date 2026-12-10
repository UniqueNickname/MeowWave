//! Acquisition requires a private manifest or an explicitly trusted rights-bearing catalogue.
mod media;
mod sources;

use std::time::Duration;

use reqwest::Client;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    connection::{decode, server_origin, Credentials, Policy},
    Kind, Result, Storage,
};
use sources::{Catalog, Manifest};

#[derive(Deserialize)]
struct Claim {
    job: Option<Job>,
}

#[derive(Deserialize)]
struct Job {
    id: String,
    fence: i64,
}

#[derive(Serialize)]
struct Lease<'a> {
    generation: i64,
    policy_revision: i64,
    job_id: &'a str,
    fence: i64,
}

#[derive(Deserialize)]
struct Target {
    kind: String,
    release_id: Option<String>,
    duration_ms: Option<i64>,
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    provider: String,
    external_key: String,
}

async fn post<T: DeserializeOwned>(
    client: &Client,
    credentials: &Credentials,
    action: &str,
    input: &impl Serialize,
) -> Result<T> {
    let endpoint =
        server_origin(&credentials.server)?.join(&format!("/v1/storage/jobs/{action}"))?;
    let response = client
        .post(endpoint)
        .bearer_auth(&credentials.credential)
        .json(input)
        .send()
        .await
        .map_err(|_| "Storage control request failed")?;
    if !response.status().is_success() {
        return Err("Storage control request rejected".into());
    }
    decode(response).await
}

impl Storage {
    pub(super) async fn work_once(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &Policy,
        cursor: &mut usize,
    ) -> Result<()> {
        let manifest = Manifest::load(&self.root)?.unwrap_or_default();
        let catalog = Catalog::load(&self.root)?;
        if manifest.entries.is_empty() && catalog.is_none() {
            return Ok(());
        }
        let kinds = ["resolve", "audio", "artwork"];
        for _ in 0..kinds.len() {
            let kind = kinds[*cursor % kinds.len()];
            *cursor = (*cursor + 1) % kinds.len();
            let claim: Claim = post(
                client,
                credentials,
                "claim",
                &json!({
                    "generation": credentials.generation,
                    "policy_revision": policy.revision,
                    "kind": kind,
                }),
            )
            .await?;
            let Some(job) = claim.job else {
                continue;
            };
            let lease = Lease {
                generation: credentials.generation,
                policy_revision: policy.revision,
                job_id: &job.id,
                fence: job.fence,
            };
            let target: Target = post(client, credentials, "describe", &lease).await?;
            let approved = if let Some((entry, source_id)) = manifest.select(&target) {
                Some((entry.clone(), source_id))
            } else if let Some(catalog) = &catalog {
                match catalog.resolve(&target).await {
                    Ok(approved) => approved,
                    Err(_) => {
                        report_failure(client, credentials, &lease, "SOURCE_UNAVAILABLE", true)
                            .await?;
                        return Ok(());
                    }
                }
            } else {
                None
            };
            let Some((entry, source_id)) = approved else {
                report_failure(client, credentials, &lease, "RIGHTS_UNVERIFIED", false).await?;
                return Ok(());
            };
            let artwork = target.kind == "artwork";
            let limit = if artwork {
                8 * 1024 * 1024
            } else {
                40 * 1024 * 1024
            };
            if fs2::available_space(&self.root)? < self.reserve.saturating_add(limit * 2) {
                report_failure(client, credentials, &lease, "DISK_FULL", true).await?;
                return Ok(());
            }
            let file = match entry.obtain(&self.root, limit).await {
                Ok(file) => file,
                Err(_) => {
                    report_failure(client, credentials, &lease, "SOURCE_UNAVAILABLE", true).await?;
                    return Ok(());
                }
            };
            let path = file.path().to_owned();
            let media = if artwork {
                media::artwork(&path)
            } else {
                media::audio(&path, source_id, target.duration_ms).await
            };
            let media = match media {
                Ok(media) => media,
                Err(_) => {
                    report_failure(client, credentials, &lease, "INVALID_MEDIA", false).await?;
                    return Ok(());
                }
            };
            // Recheck policy and lease before persisting and publishing.
            let _: Value = post(client, credentials, "renew", &lease).await?;
            let kind = if artwork { Kind::Artwork } else { Kind::Audio };
            let size = file.as_file().metadata()?.len();
            self.quarantine_corrupt(kind, &entry.sha256, size).await?;
            if self
                .stage_with_budget(kind, &path, &entry.sha256, policy.disk_budget_bytes)
                .await
                .is_err()
            {
                report_failure(client, credentials, &lease, "DISK_FULL", true).await?;
                return Ok(());
            }
            let payload = json!({
                "lease": lease,
                "digest": entry.sha256,
                "size_bytes": size,
                "provenance": entry.permission,
                "media": media,
            });
            // Completion is idempotent, including a lost first response.
            let completion: Result<Value> = post(client, credentials, "complete", &payload).await;
            if completion.is_err() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let _: Value = post(client, credentials, "complete", &payload).await?;
            }
            return Ok(());
        }
        Ok(())
    }
}

async fn report_failure(
    client: &Client,
    credentials: &Credentials,
    lease: &Lease<'_>,
    code: &str,
    retryable: bool,
) -> Result<()> {
    let _: Value = post(
        client,
        credentials,
        "fail",
        &json!({
            "generation": lease.generation,
            "job_id": lease.job_id,
            "fence": lease.fence,
            "error_code": code,
            "retryable": retryable,
        }),
    )
    .await?;
    Ok(())
}
