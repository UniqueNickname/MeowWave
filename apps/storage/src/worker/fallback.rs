//! Receive a managed client file directly on Storage, then complete the normal
//! fenced job. The central server only sees authorization and media metadata.
use std::{path::Path, time::Duration};

use axum::{
    body::Body,
    http::{header, HeaderMap, StatusCode},
};
use futures_util::StreamExt;
use meowwave_native_music::audio_provenance::{
    declared_origin_from_header, declared_origin_header, AudioOrigin,
    DECLARED_IMPORT_ORIGIN_HEADER, LOCAL_FILE_HEADER, ORIGIN_HEADER,
};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;

use super::{
    failure::Failure, media, post, post_with_origin, renew_during, report_failure, Lease, Target,
};
use crate::{connection::Credentials, hash_file_async, valid_digest, Kind, Storage};

mod artwork;

const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const PROVENANCE: &str = "configured authorized library; verified managed client copy";

#[derive(Deserialize)]
struct Claim {
    job_id: String,
    fence: i64,
    policy_revision: i64,
    disk_budget_bytes: u64,
}

pub(super) fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

pub(super) fn transfer_headers(headers: &HeaderMap) -> Option<(&str, &str, u64, i64)> {
    let (scheme, ticket) =
        single_header(headers, header::AUTHORIZATION.as_str())?.split_once(' ')?;
    let digest = single_header(headers, "x-meowwave-sha256")?;
    let size: u64 = single_header(headers, header::CONTENT_LENGTH.as_str())?
        .parse()
        .ok()?;
    let duration: i64 = single_header(headers, "x-meowwave-duration-ms")?
        .parse()
        .ok()?;
    (scheme.eq_ignore_ascii_case("Bearer")
        && (1..=4096).contains(&ticket.len())
        && valid_digest(digest)
        && size > 0
        && i64::try_from(size).is_ok()
        && ((1..=1_205_000).contains(&duration) || (duration == 0 && size <= 8 * 1024 * 1024)))
        .then_some((ticket, digest, size, duration))
}

pub(super) async fn receive(
    body: Body,
    path: &Path,
    digest: &str,
    size: u64,
) -> Result<(), Failure> {
    let mut stream = body.into_data_stream();
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await
        .map_err(Failure::io)?;
    let mut received = 0_u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| Failure::Network)?;
        received = received
            .checked_add(chunk.len() as u64)
            .ok_or(Failure::InvalidMedia)?;
        if received > size {
            return Err(Failure::InvalidMedia);
        }
        file.write_all(&chunk).await.map_err(Failure::io)?;
    }
    file.sync_all().await.map_err(Failure::io)?;
    drop(file);
    if received != size {
        return Err(Failure::Network);
    }
    let mut file = tokio::fs::File::open(path).await.map_err(Failure::io)?;
    let verified =
        hash_file_async(&mut file).await.map_err(Failure::io)? == (digest.to_owned(), size);
    if !verified {
        return Err(Failure::InvalidMedia);
    }
    Ok(())
}

impl Storage {
    pub(crate) async fn upload_fallback(
        &self,
        client: &Client,
        credentials: &Credentials,
        headers: HeaderMap,
        body: Body,
    ) -> StatusCode {
        let Some((ticket, digest, size, duration)) = transfer_headers(&headers) else {
            return StatusCode::BAD_REQUEST;
        };
        let Ok(_writer) = self.write_slot.try_acquire() else {
            return StatusCode::SERVICE_UNAVAILABLE;
        };
        // A verified, previously staged album cover takes precedence over
        // a different client thumbnail. The signed release placement is the
        // only input to this lookup; the normal claim still rechecks authority.
        let existing = if duration == 0 {
            artwork::existing(self, credentials, ticket).await
        } else {
            None
        };
        let (digest, size) = existing
            .as_ref()
            .map_or((digest, size), |copy| (copy.digest.as_str(), copy.size));
        let origin = (duration > 0)
            .then(|| single_header(&headers, ORIGIN_HEADER))
            .flatten()
            .and_then(AudioOrigin::from_header)
            .and_then(|origin| origin.header_value());
        let local_file = duration > 0
            && origin.is_none()
            && single_header(&headers, LOCAL_FILE_HEADER) == Some("1");
        let import_label = local_file
            .then(|| single_header(&headers, DECLARED_IMPORT_ORIGIN_HEADER))
            .flatten()
            .and_then(declared_origin_from_header)
            .as_deref()
            .and_then(declared_origin_header);
        let Ok(claim) = post_with_origin::<Claim>(
            client,
            credentials,
            "fallback-claim",
            &json!({"generation":credentials.generation,"ticket":ticket,
                "digest":digest,"size_bytes":size,"duration_ms":duration}),
            origin.as_deref(),
            local_file,
            import_label.as_deref(),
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
        let transfer = self.receive_fallback(
            client,
            credentials,
            &lease,
            &claim,
            digest,
            size,
            duration,
            body,
            existing.as_ref().map(|copy| copy.path.as_path()),
            local_file,
        );
        let transfer = tokio::time::timeout(TRANSFER_TIMEOUT, transfer);
        let result = match renew_during(transfer, || {
            post::<Value>(client, credentials, "renew", &lease)
        })
        .await
        {
            Ok(result) => result.unwrap_or(Err(Failure::Network)),
            Err(error) => Err(Failure::classify(error.as_ref())),
        };
        match result {
            Ok(()) => {
                println!(
                    "Storage job {}: completed from client {}",
                    claim.job_id,
                    if duration == 0 { "artwork" } else { "audio" }
                );
                StatusCode::NO_CONTENT
            }
            Err(code) => {
                // Invalid bytes from one client do not rule out another source.
                // A stale lease must not publish or report a new failure.
                if code != Failure::Cancelled {
                    let retryable = code.retryable() || code == Failure::InvalidMedia;
                    let _ =
                        report_failure(client, credentials, &lease, code.code(), retryable).await;
                }
                eprintln!(
                    "Storage job {} ({}): local client transfer failed: {code}",
                    claim.job_id,
                    if duration == 0 { "artwork" } else { "audio" }
                );
                match code {
                    Failure::InvalidMedia => StatusCode::UNPROCESSABLE_ENTITY,
                    Failure::DiskFull => StatusCode::INSUFFICIENT_STORAGE,
                    Failure::Cancelled => StatusCode::CONFLICT,
                    _ => StatusCode::SERVICE_UNAVAILABLE,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn receive_fallback(
        &self,
        client: &Client,
        credentials: &Credentials,
        lease: &Lease<'_>,
        claim: &Claim,
        digest: &str,
        size: u64,
        duration: i64,
        body: Body,
        existing: Option<&Path>,
        local_file: bool,
    ) -> Result<(), Failure> {
        let target: Target = post(client, credentials, "describe", lease)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        let kind = match target.kind.as_str() {
            "artwork" if duration == 0 => Kind::Artwork,
            "resolve" | "audio" if duration > 0 => Kind::Audio,
            _ => return Err(Failure::InvalidMedia),
        };
        let used: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(size_bytes),0) FROM staged_objects
             WHERE state<>'missing' AND NOT (kind=? AND digest=?)",
        )
        .bind(kind.directory())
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
        if existing.is_none() && size > budget.min(available) {
            return Err(Failure::DiskFull);
        }
        let directory = tempfile::tempdir_in(self.root.join("temporary")).map_err(Failure::io)?;
        let path = existing.map_or_else(|| directory.path().join("client-object"), Path::to_owned);
        if existing.is_none() {
            receive(body, &path, digest, size).await?;
        }
        // Compare with the verified local copy's duration, not a catalog
        // estimate the user may have explicitly chosen to override.
        let media = if duration == 0 {
            media::artwork(&path).map_err(|error| Failure::media(error.as_ref()))?
        } else {
            let mut audio = media::audio(&path, String::new(), Some(duration))
                .await
                .map_err(|error| Failure::media(error.as_ref()))?;
            audio["source_id"] = Value::Null;
            audio
        };
        let mut placement = target.placement.clone();
        if local_file && duration > 0 {
            placement.complete_from_file(&path).await;
        }
        post::<Value>(client, credentials, "renew", lease)
            .await
            .map_err(|error| Failure::classify(error.as_ref()))?;
        let relative = placement
            .relative_path(target.title.as_deref(), &media, digest)
            .map_err(|error| Failure::media(error.as_ref()))?;
        self.persist_object(
            kind,
            &relative,
            &path,
            digest,
            size,
            claim.disk_budget_bytes,
        )
        .await?;
        let payload = json!({
            "lease":lease,"digest":digest,"size_bytes":size,
            "provenance":PROVENANCE,"media":media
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
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn upload_requires_one_bounded_digest_and_length() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer ticket"),
        );
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("3"));
        headers.insert(
            "x-meowwave-sha256",
            HeaderValue::from_str(&"a".repeat(64)).unwrap(),
        );
        assert!(transfer_headers(&headers).is_none());
        headers.insert("x-meowwave-duration-ms", HeaderValue::from_static("0"));
        assert_eq!(transfer_headers(&headers).unwrap().3, 0);
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("8388609"));
        assert!(transfer_headers(&headers).is_none());
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("3"));
        headers.insert("x-meowwave-duration-ms", HeaderValue::from_static("1000"));
        assert_eq!(transfer_headers(&headers).unwrap().2, 3);
        assert_eq!(transfer_headers(&headers).unwrap().3, 1000);
        headers.append(header::CONTENT_LENGTH, HeaderValue::from_static("3"));
        assert!(transfer_headers(&headers).is_none());
    }

    #[tokio::test]
    async fn incomplete_or_wrong_bytes_never_pass_verification() {
        let dir = tempfile::tempdir().unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(
            receive(Body::from("abc"), &dir.path().join("ok"), digest, 3)
                .await
                .is_ok()
        );
        assert!(
            receive(Body::from("ab"), &dir.path().join("short"), digest, 3)
                .await
                .is_err()
        );
        assert!(
            receive(Body::from("abcd"), &dir.path().join("long"), digest, 3)
                .await
                .is_err()
        );
        assert!(
            receive(Body::from("xyz"), &dir.path().join("wrong"), digest, 3)
                .await
                .is_err()
        );
    }
}
