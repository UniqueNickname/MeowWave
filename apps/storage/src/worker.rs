//! Automatic acquisition from stable catalog sources on an authorized Storage node.
mod artwork;
mod fallback;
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
            let used: i64 = sqlx::query_scalar(
                "SELECT coalesce(sum(size_bytes), 0) FROM staged_objects WHERE state <> 'missing'",
            )
            .fetch_one(&self.database)
            .await?;
            let budget = self
                .budget
                .min(policy.disk_budget_bytes)
                .saturating_sub(u64::try_from(used)?);
            let available = fs2::available_space(&self.root)?.saturating_sub(self.reserve) / 2;
            let acquisition_budget = budget.min(available);
            if acquisition_budget == 0 && !artwork {
                report_failure(client, credentials, &lease, "DISK_FULL", true).await?;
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
                Ok::<_, sources::Failure>((acquired, placement, images))
            };
            tokio::pin!(acquisition);
            let acquired = loop {
                tokio::select! {
                    result = &mut acquisition => break result,
                    () = tokio::time::sleep(Duration::from_secs(15)) => {
                        let current = self.heartbeat(client, credentials).await?
                            .ok_or("Storage credential rejected")?;
                        if current.revision != policy.revision {
                            return Err("Storage policy changed during download".into());
                        }
                        let _: Value = post(client, credentials, "renew", &lease).await?;
                    }
                }
            };
            let (acquired, placement, images) = match acquired {
                Ok(acquired) => acquired,
                Err(error) => {
                    let report = report_failure(
                        client,
                        credentials,
                        &lease,
                        error.code(),
                        error.retryable(),
                    )
                    .await?;
                    if job.attempt == 1 || report["status"] == "failed" {
                        eprintln!(
                            "Storage job {} ({}): {} ({})",
                            job.id,
                            target.kind,
                            error.code(),
                            report["status"]
                        );
                    }
                    return Ok(());
                }
            };
            // Recheck policy and lease before persisting and publishing.
            let _: Value = post(client, credentials, "renew", &lease).await?;
            let kind = if artwork { Kind::Artwork } else { Kind::Audio };
            let relative = placement.relative_path(
                target.title.as_deref(),
                &acquired.media,
                &acquired.digest,
            )?;
            self.register_path(kind, &acquired.digest, &relative)
                .await?;
            self.quarantine_corrupt(kind, &acquired.digest, acquired.size)
                .await?;
            if self
                .stage_with_budget(
                    kind,
                    &acquired.path,
                    &acquired.digest,
                    policy.disk_budget_bytes,
                )
                .await
                .is_err()
            {
                report_failure(client, credentials, &lease, "DISK_FULL", true).await?;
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
