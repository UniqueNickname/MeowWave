//! Automatic acquisition from stable catalog sources on an authorized Storage node.
mod artwork;
pub(crate) mod failure;
mod fallback;
mod media;
mod sources;

use std::time::Duration;

use reqwest::Client;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use failure::Failure;

use super::{
    connection::{decode, server_origin, Credentials, Policy},
    Kind, Result, Storage,
};

#[derive(Deserialize)]
struct Claim {
    job: Option<Job>,
}

#[derive(Deserialize)]
struct Job {
    id: String,
    fence: i64,
    attempt: i64,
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
    #[serde(default)]
    placement: crate::layout::Placement,
    title: Option<String>,
    release_mbid: Option<String>,
    release_group_mbid: Option<String>,
    duration_ms: Option<i64>,
    sources: Vec<Source>,
}

#[derive(Deserialize)]
struct Source {
    id: String,
    provider: String,
    external_key: String,
    observed_duration_ms: Option<i64>,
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
        .map_err(|_| Failure::Network)?;
    if !response.status().is_success() {
        return Err(match response.status().as_u16() {
            401 | 403 | 409 => Failure::Cancelled,
            429 | 502 | 503 | 504 => Failure::Network,
            _ => Failure::Internal,
        }
        .into());
    }
    decode(response).await
}

impl Storage {
    async fn acquisition_budget(&self, policy: &Policy) -> std::result::Result<u64, Failure> {
        let used: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(size_bytes), 0) FROM staged_objects WHERE state <> 'missing'",
        )
        .fetch_one(&self.database)
        .await
        .map_err(|error| Failure::classify(&error))?;
        let budget = self
            .budget
            .min(policy.disk_budget_bytes)
            .saturating_sub(u64::try_from(used).map_err(|_| Failure::DatabaseError)?);
        let available = fs2::available_space(&self.root)
            .map_err(Failure::io)?
            .saturating_sub(self.reserve)
            / 2;
        Ok(budget.min(available))
    }

    async fn persist_acquired(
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

    async fn persist_object(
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

    pub(super) async fn work_once(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &Policy,
        cursor: &mut usize,
    ) -> Result<()> {
        let Ok(_writer) = self.write_slot.try_acquire() else {
            return Ok(());
        };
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
            let artwork = target.kind == "artwork";
            let acquisition_budget = match self.acquisition_budget(policy).await {
                Ok(budget) => budget,
                Err(error) => {
                    report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                    return Ok(());
                }
            };
            if acquisition_budget == 0 && !artwork {
                report_job_failure(
                    client,
                    credentials,
                    &lease,
                    &job,
                    &target,
                    Failure::DiskFull,
                )
                .await?;
                return Ok(());
            }
            let acquisition = async {
                let acquired = sources::acquire(self, &target, acquisition_budget).await?;
                let mut placement = target.placement.clone();
                let images = if artwork {
                    Vec::new()
                } else {
                    artwork::discover(&target, &mut placement).await
                };
                Ok::<_, Failure>((acquired, placement, images))
            };
            tokio::pin!(acquisition);
            let acquired = loop {
                tokio::select! {
                    result = &mut acquisition => break result,
                    () = tokio::time::sleep(Duration::from_secs(15)) => {
                        let current = self.heartbeat(client, credentials).await?
                            .ok_or(Failure::Cancelled)?;
                        if current.revision != policy.revision {
                            return Err(Failure::Cancelled.into());
                        }
                        let _: Value = post(client, credentials, "renew", &lease).await?;
                    }
                }
            };
            let (acquired, placement, images) = match acquired {
                Ok(acquired) => acquired,
                Err(error) => {
                    report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                    return Ok(());
                }
            };
            // Recheck policy and lease before persisting and publishing.
            let _: Value = post(client, credentials, "renew", &lease).await?;
            let kind = if artwork { Kind::Artwork } else { Kind::Audio };
            if let Err(error) = self
                .persist_acquired(
                    kind,
                    &target,
                    &placement,
                    &acquired,
                    policy.disk_budget_bytes,
                )
                .await
            {
                report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                return Ok(());
            }
            let payload = json!({
                "lease": lease,
                "digest": acquired.digest,
                "size_bytes": acquired.size,
                "provenance": acquired.provenance,
                "media": acquired.media,
            });
            // Completion is idempotent, including a lost first response.
            let completion: Result<Value> = post(client, credentials, "complete", &payload).await;
            if completion.is_err() {
                tokio::time::sleep(Duration::from_millis(250)).await;
                let _: Value = post(client, credentials, "complete", &payload).await?;
            }
            for image in images {
                if let Err(error) =
                    artwork::save(self, &placement, image, policy.disk_budget_bytes).await
                {
                    eprintln!("Storage artwork sidecar unavailable: {error}");
                }
            }
            println!("Storage job {}: completed", job.id);
            return Ok(());
        }
        Ok(())
    }
}

async fn report_job_failure(
    client: &Client,
    credentials: &Credentials,
    lease: &Lease<'_>,
    job: &Job,
    target: &Target,
    error: Failure,
) -> Result<()> {
    let report =
        report_failure(client, credentials, lease, error.code(), error.retryable()).await?;
    if job.attempt == 1 || report["status"] == "failed" {
        eprintln!(
            "Storage job {} ({}): {} ({})",
            job.id,
            target.kind,
            error.code(),
            report["status"]
        );
    }
    Ok(())
}

async fn report_failure(
    client: &Client,
    credentials: &Credentials,
    lease: &Lease<'_>,
    code: &str,
    retryable: bool,
) -> Result<Value> {
    post(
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
    .await
}
