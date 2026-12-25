//! Audio-only download workers transfer verified bytes to the owning Storage.
use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{header, HeaderMap, StatusCode},
};
use meowwave_native_music::matching::duration_matches;
use reqwest::{Client, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::OwnedSemaphorePermit;
use zeroize::Zeroize;

use super::{
    failure::Failure,
    fallback::{receive, single_header, transfer_headers},
    media, post, refresh_session, renew_during, report_failure, report_job_failure,
    source_statistics, sources, Job, Lease, Target,
};
use crate::{
    connection::{decode, server_origin, Credentials, Policy},
    Kind, Result, Storage,
};

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct DownloadClaim {
    job: Option<Job>,
    download: Option<Destination>,
}

#[derive(Deserialize)]
struct Destination {
    endpoint: String,
    ticket: String,
}

impl Drop for Destination {
    fn drop(&mut self) {
        self.ticket.zeroize();
    }
}

#[derive(Deserialize)]
struct OwnerClaim {
    job_id: String,
    fence: i64,
    policy_revision: i64,
    disk_budget_bytes: u64,
    #[serde(default)]
    cache_policy: Option<crate::online_cache::CachePolicy>,
}

async fn control<T: DeserializeOwned>(
    client: &Client,
    credentials: &Credentials,
    action: &str,
    input: &impl Serialize,
) -> Result<T> {
    let endpoint =
        server_origin(&credentials.server)?.join(&format!("/v1/storage/download/{action}"))?;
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

fn destination_url(endpoint: &str) -> Result<Url> {
    let url = Url::parse(endpoint).map_err(|_| Failure::Internal)?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
    {
        return Err(Failure::PermissionDenied.into());
    }
    Ok(url.join("/v1/objects/audio/download")?)
}

async fn upload(
    destination: &Destination,
    acquired: &sources::Acquired,
) -> std::result::Result<(), Failure> {
    let source = acquired.media["source_id"]
        .as_str()
        .ok_or(Failure::InvalidMedia)?;
    let duration = acquired.media["duration_ms"]
        .as_i64()
        .ok_or(Failure::InvalidMedia)?;
    upload_file(
        destination,
        &acquired.path,
        acquired.size,
        &acquired.digest,
        source,
        duration,
    )
    .await
}

async fn upload_file(
    destination: &Destination,
    path: &std::path::Path,
    size: u64,
    digest: &str,
    source: &str,
    duration: i64,
) -> std::result::Result<(), Failure> {
    let endpoint = destination_url(&destination.endpoint)
        .map_err(|error| Failure::classify(error.as_ref()))?;
    let file = tokio::fs::File::open(path).await.map_err(Failure::io)?;
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(TRANSFER_TIMEOUT)
        .build()
        .map_err(|_| Failure::Internal)?;
    let response = client
        .put(endpoint)
        .bearer_auth(&destination.ticket)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, size)
        .header("x-meowwave-sha256", digest)
        .header("x-meowwave-duration-ms", duration)
        .header("x-meowwave-source-id", source)
        .body(reqwest::Body::from(file))
        .send()
        .await
        .map_err(|_| Failure::Network)?;
    match response.status() {
        StatusCode::NO_CONTENT => Ok(()),
        StatusCode::INSUFFICIENT_STORAGE => Err(Failure::DiskFull),
        StatusCode::UNPROCESSABLE_ENTITY => Err(Failure::InvalidMedia),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::CONFLICT => {
            Err(Failure::Cancelled)
        }
        _ => Err(Failure::Network),
    }
}

impl Storage {
    pub(crate) async fn download_once(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &Policy,
        writer: &Arc<OwnedSemaphorePermit>,
    ) -> Result<()> {
        let reply: DownloadClaim = control(
            client,
            credentials,
            "claim",
            &json!({"generation": credentials.generation, "policy_revision": policy.revision}),
        )
        .await?;
        let (Some(job), Some(destination)) = (reply.job, reply.download) else {
            return Ok(());
        };
        let lease = Lease {
            generation: credentials.generation,
            policy_revision: policy.revision,
            job_id: &job.id,
            fence: job.fence,
        };
        let target: Target = post(client, credentials, "describe", &lease).await?;
        if !matches!(target.kind.as_str(), "resolve" | "audio") {
            return Err(Failure::Internal.into());
        }
        // Each acquisition receives a conservative share of the temporary
        // budget. The main node independently enforces its own disk budget.
        let budget = match self.acquisition_budget(policy).await {
            Ok(budget) => {
                target
                    .cache_policy
                    .as_ref()
                    .map_or(budget, |cache| budget.min(cache.limit_bytes))
                    / u64::from(policy.max_concurrent_jobs)
            }
            Err(error) => {
                report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                return Ok(());
            }
        };
        if budget == 0 {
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
        let unavailable =
            meowwave_native_music::provider_registry::central::SourceSnapshot::unavailable();
        let central = policy.source_policy.as_ref().unwrap_or(&unavailable);
        let mut samples = source_statistics::Samples::default();
        let lease_ref = &lease;
        let work = async {
            refresh_session(client, credentials, central).await;
            sources::acquire(
                self,
                &target,
                budget,
                writer,
                &mut samples,
                central,
                Some((client, credentials, lease_ref)),
                || async move {
                    post::<Value>(client, credentials, "renew", lease_ref)
                        .await
                        .map(|_| ())
                        .map_err(|_| Failure::Network)
                },
            )
            .await
        };
        let result =
            renew_during(work, || post::<Value>(client, credentials, "renew", &lease)).await?;
        samples.report(client, credentials, &lease).await;
        let acquired = match result {
            Ok(acquired) => acquired,
            Err(error) => {
                report_job_failure(client, credentials, &lease, &job, &target, error).await?;
                return Ok(());
            }
        };
        // Refresh the worker lease immediately before sending. The receiver
        // takes ownership and renews the replacement lease during the PUT.
        // Renewing the old fence while uploading would cancel a valid transfer.
        for retry in 0..3 {
            let _: Value = post(client, credentials, "renew", &lease).await?;
            match upload(&destination, &acquired).await {
                Ok(()) => return Ok(()),
                Err(Failure::Network) if retry < 2 => {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                Err(error) => {
                    // The owner may already have taken over and recorded the
                    // outcome. A report using the old fence cannot change it.
                    let _ =
                        report_job_failure(client, credentials, &lease, &job, &target, error).await;
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    pub(crate) async fn upload_download(
        &self,
        client: &Client,
        credentials: &Credentials,
        headers: HeaderMap,
        body: Body,
    ) -> StatusCode {
        let Some((ticket, digest, size, duration)) = transfer_headers(&headers) else {
            return StatusCode::BAD_REQUEST;
        };
        let Some(source_id) = single_header(&headers, "x-meowwave-source-id") else {
            return StatusCode::BAD_REQUEST;
        };
        if duration == 0 || source_id.is_empty() || source_id.len() > 128 {
            return StatusCode::BAD_REQUEST;
        }
        let Ok(Ok(_writer)) =
            tokio::time::timeout(Duration::from_secs(30), self.write_slot.acquire()).await
        else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        let Ok(claim) = control::<OwnerClaim>(
            client,
            credentials,
            "receive",
            &json!({"generation": credentials.generation, "ticket": ticket}),
        )
        .await
        else {
            return StatusCode::CONFLICT;
        };
        let lease = Lease {
            generation: credentials.generation,
            policy_revision: claim.policy_revision,
            job_id: &claim.job_id,
            fence: claim.fence,
        };
        let transfer = self.receive_download(
            client,
            credentials,
            &lease,
            &claim,
            digest,
            size,
            duration,
            source_id,
            body,
        );
        let result = match renew_during(tokio::time::timeout(TRANSFER_TIMEOUT, transfer), || {
            post::<Value>(client, credentials, "renew", &lease)
        })
        .await
        {
            Ok(result) => result.unwrap_or(Err(Failure::Network)),
            Err(error) => Err(Failure::classify(error.as_ref())),
        };
        match result {
            Ok(()) => StatusCode::NO_CONTENT,
            Err(error) => {
                if error != Failure::Cancelled {
                    let _ = report_failure(
                        client,
                        credentials,
                        &lease,
                        error.code(),
                        error != Failure::NoBetterQuality,
                    )
                    .await;
                }
                match error {
                    Failure::InvalidMedia | Failure::NoBetterQuality => {
                        StatusCode::UNPROCESSABLE_ENTITY
                    }
                    Failure::DiskFull => StatusCode::INSUFFICIENT_STORAGE,
                    Failure::Cancelled => StatusCode::CONFLICT,
                    _ => StatusCode::SERVICE_UNAVAILABLE,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn receive_download(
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
        receive(body, &path, digest, size).await?;
        let media = media::audio(&path, source.id.clone(), Some(expected as i64))
            .await
            .map_err(|error| Failure::media(error.as_ref()))?;
        super::quality::accept(target.quality_baseline.as_ref(), digest, &media)?;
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

#[cfg(test)]
mod tests;
