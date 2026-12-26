//! Automatic acquisition from stable catalog sources on an authorized Storage node.
mod artwork;
mod external;
pub(crate) mod failure;
mod fallback;
pub(super) mod media;
mod persist;
mod progress;
mod quality;
mod source_statistics;
mod sources;

use std::{future::Future, sync::Arc, time::Duration};
use tokio::sync::OwnedSemaphorePermit;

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
    manual_youtube_id: Option<String>,
    #[serde(default)]
    manual_ignore_duration: bool,
    #[serde(default)]
    source_preferences: Option<Vec<meowwave_native_music::MusicProvider>>,
    #[serde(default)]
    cache_policy: Option<crate::online_cache::CachePolicy>,
    #[serde(default)]
    cache_candidate: Option<crate::online_cache::Promotion>,
    #[serde(default)]
    placement: crate::layout::Placement,
    #[serde(default)]
    search_artist: Option<String>,
    #[serde(default)]
    search_artist_aliases: Vec<String>,
    #[serde(default)]
    quality_baseline: Option<meowwave_native_music::audio_quality::QualityBaseline>,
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
    post_with_origin(client, credentials, action, input, None, false, None).await
}

async fn post_with_origin<T: DeserializeOwned>(
    client: &Client,
    credentials: &Credentials,
    action: &str,
    input: &impl Serialize,
    origin: Option<&str>,
    local_file: bool,
    import_label: Option<&str>,
) -> Result<T> {
    let endpoint =
        server_origin(&credentials.server)?.join(&format!("/v1/storage/jobs/{action}"))?;
    let request = client
        .post(endpoint)
        .bearer_auth(&credentials.credential)
        .json(input);
    let request = match origin {
        Some(value) => request.header(
            meowwave_native_music::audio_provenance::ORIGIN_HEADER,
            value,
        ),
        None => request,
    };
    let request = if local_file {
        request.header(
            meowwave_native_music::audio_provenance::LOCAL_FILE_HEADER,
            "1",
        )
    } else {
        request
    };
    let request = match import_label.filter(|_| local_file && origin.is_none()) {
        Some(label) => request.header(
            meowwave_native_music::audio_provenance::DECLARED_IMPORT_ORIGIN_HEADER,
            label,
        ),
        None => request,
    };
    let response = request.send().await.map_err(|_| Failure::Network)?;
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

/// Shares the newest client-resolved Monochrome session with the adapter
/// before an audio job. A missing or expired session only costs one attempt:
/// the adapter reports AUTH_REQUIRED and the client solves Turnstile again.
async fn refresh_session(
    client: &Client,
    credentials: &Credentials,
    policy: &meowwave_native_music::provider_registry::central::SourceSnapshot,
) {
    use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
    if !policy.allows(SourceOperation::Download, SourceId::Monochrome) {
        return;
    }
    let reply: Result<Value> = post(
        client,
        credentials,
        "monochrome-session",
        &json!({"generation": credentials.generation}),
    )
    .await;
    let session = reply.ok().and_then(|value| {
        value["session"].as_str().map(|session| {
            (
                session.to_owned(),
                value["expires_at"].as_u64().unwrap_or_default(),
            )
        })
    });
    meowwave_native_music::set_session(session);
}

impl Storage {
    async fn acquisition_budget(&self, policy: &Policy) -> std::result::Result<u64, Failure> {
        // Evictable online cache must not reserve the permanent acquisition
        // budget. The owning Storage trims it again using measured bytes.
        let used: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(size_bytes),0) FROM staged_objects WHERE state<>'missing'",
        )
        .fetch_one(&self.database)
        .await
        .map_err(|error| Failure::classify(&error))?;
        let used = u64::try_from(used).map_err(|_| Failure::DatabaseError)?;
        let budget = self
            .budget
            .min(policy.disk_budget_bytes)
            .saturating_sub(used);
        let available = fs2::available_space(&self.root)
            .map_err(Failure::io)?
            .saturating_sub(self.reserve)
            / 2;
        Ok(budget.min(available))
    }

    pub(super) async fn work_once(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &Policy,
        cursor: &mut usize,
        writer: &Arc<OwnedSemaphorePermit>,
    ) -> Result<()> {
        // The media lane holds write_slot across housekeeping and acquisition.
        if let Some(cache) = policy.cache_policy.as_ref() {
            let _ = self
                .trim_cache(
                    client,
                    credentials,
                    cache,
                    policy.disk_budget_bytes,
                    0,
                    0,
                    None,
                )
                .await;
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
            let artwork = target.kind == "artwork";
            if let Some(candidate) = target.cache_candidate.as_ref() {
                let promotion = self.promote_online_cache(
                    client,
                    credentials,
                    &lease,
                    &target,
                    candidate,
                    policy.disk_budget_bytes,
                );
                match renew_during(promotion, || {
                    post::<Value>(client, credentials, "renew", &lease)
                })
                .await?
                {
                    Ok(()) => {}
                    Err(error) => {
                        report_job_failure(client, credentials, &lease, &job, &target, error)
                            .await?
                    }
                }
                return Ok(());
            }

            let acquisition_budget = match self.acquisition_budget(policy).await {
                Ok(budget) => budget,
                Err(error) => {
                    report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                    return Ok(());
                }
            };
            let acquisition_budget = target
                .cache_policy
                .as_ref()
                .map_or(acquisition_budget, |cache| {
                    acquisition_budget.min(cache.limit_bytes)
                });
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
            let mut samples = source_statistics::Samples::default();
            let source_policy = policy.source_policy.as_ref();
            let unavailable =
                meowwave_native_music::provider_registry::central::SourceSnapshot::unavailable();
            let source_policy = source_policy.unwrap_or(&unavailable);
            let lease_ref = &lease;
            let acquisition = async {
                refresh_session(client, credentials, source_policy).await;
                let acquired = sources::acquire(
                    self,
                    &target,
                    acquisition_budget,
                    writer,
                    &mut samples,
                    source_policy,
                    Some((client, credentials, lease_ref)),
                    || async move {
                        post::<Value>(client, credentials, "renew", lease_ref)
                            .await
                            .map(|_| ())
                            .map_err(|_| Failure::Network)
                    },
                )
                .await?;
                let mut placement = target.placement.clone();
                let images = if artwork || target.cache_policy.is_some() {
                    Vec::new()
                } else {
                    artwork::discover(&target, &mut placement, source_policy).await
                };
                Ok::<_, Failure>((acquired, placement, images))
            };
            let acquired = renew_during(acquisition, || {
                post::<Value>(client, credentials, "renew", &lease)
            })
            .await?;
            let (acquired, placement, images) = match acquired {
                Ok(acquired) => acquired,
                Err(error) => {
                    if job.attempt == 1 || job.attempt >= 6 {
                        eprintln!(
                            "Storage job {} ({}): acquisition: {}",
                            job.id,
                            target.kind,
                            if artwork {
                                "no usable artwork; see failure code".to_owned()
                            } else {
                                samples.summary()
                            }
                        );
                    }
                    samples.report(client, credentials, &lease).await;
                    report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                    return Ok(());
                }
            };
            // Recheck policy and lease before persisting and publishing.
            let _: Value = post(client, credentials, "renew", &lease).await?;
            let kind = if artwork { Kind::Artwork } else { Kind::Audio };
            let persist = async {
                if let Some(cache) = target.cache_policy.as_ref() {
                    self.persist_cache(
                        client,
                        credentials,
                        cache,
                        policy.disk_budget_bytes,
                        &acquired.path,
                        &acquired.digest,
                        acquired.size,
                    )
                    .await
                    .map_err(|error| Failure::classify(error.as_ref()))
                } else {
                    if let Some(cache) = policy.cache_policy.as_ref() {
                        self.trim_cache(
                            client,
                            credentials,
                            cache,
                            policy.disk_budget_bytes,
                            0,
                            acquired.size,
                            None,
                        )
                        .await
                        .map_err(|error| Failure::classify(error.as_ref()))?;
                    }
                    self.persist_acquired(
                        kind,
                        &target,
                        &placement,
                        &acquired,
                        policy.disk_budget_bytes,
                    )
                    .await
                }
            };
            if let Err(error) = renew_during(persist, || {
                post::<Value>(client, credentials, "renew", &lease)
            })
            .await?
            {
                eprintln!(
                    "Storage job {} ({}): persistence failed: {}",
                    job.id,
                    target.kind,
                    error.code()
                );
                samples.invalidate_success();
                samples.report(client, credentials, &lease).await;
                report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                return Ok(());
            }
            samples.report(client, credentials, &lease).await;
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
            println!(
                "Storage job {} ({}): completed via external acquisition",
                job.id, target.kind
            );
            return Ok(());
        }
        Ok(())
    }
}

// Lease renewals are fenced job operations, not node heartbeats. Dropping
// the work on renewal failure prevents stale persistence/publication.
async fn renew_during<T, F: Future<Output = Result<Value>>>(
    work: impl Future<Output = T>,
    mut renew: impl FnMut() -> F,
) -> Result<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            result = &mut work => return Ok(result),
            () = tokio::time::sleep(Duration::from_secs(15)) => { renew().await?; }
        }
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
            "Storage job {} ({}), attempt {}: {} ({})",
            job.id,
            target.kind,
            job.attempt,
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

#[cfg(test)]
mod lease_tests;
