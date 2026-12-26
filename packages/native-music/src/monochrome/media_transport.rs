//! Existing media transport, with opt-in diagnostics only (no raw URLs or responses).
use super::{clean, client, diag, media_host, session, BASE, EXTERNAL, MAX_AUDIO, SESSION};
use crate::{
    provider_registry::{diagnostics, DomainRole, ProviderId},
    MusicError,
};
use reqwest::{StatusCode, Url};
use serde_json::Value;
use std::{
    io::Write,
    path::Path,
    time::{Duration, SystemTime},
};

async fn get(url: Url, phase: &'static str) -> Result<reqwest::Response, MusicError> {
    if !media_host(&url, phase) {
        return Err(diag::failure(phase, "invalid_media_location"));
    }
    let response = crate::transport::send(client()?.get(url))
        .await
        .map_err(|error| diag::transport(phase, &error))?;
    if let Some(host) = response.url().host_str() {
        diagnostics::record(ProviderId::Monochrome, DomainRole::Media, host);
    }
    diag::http(phase, response.status());
    Ok(response)
}

pub(super) async fn play(id: &str, failed: Option<&str>) -> Result<(Url, String), MusicError> {
    let mut token = session().await?;
    let mut refreshed = false;
    let mut attempts = 0;
    loop {
        attempts += 1;
        if attempts > 3 {
            return Err(diag::failure("play", "retry_limit"));
        }
        let mut url = Url::parse(&format!("{BASE}/v2/play/{}", id))
            .map_err(|_| diag::failure("play", "request_setup_failed"))?;
        url.query_pairs_mut()
            .append_pair("q", "lossless")
            .append_pair("s", &token);
        if let Some(rid) = failed {
            url.query_pairs_mut().append_pair("failed", rid);
        }
        let response = get(url, "play").await?;
        match response.status() {
            StatusCode::OK => {
                let value: Value = response
                    .json()
                    .await
                    .map_err(|_| diag::failure("play", "invalid_response_json"))?;
                let rid = clean(&value["rid"], 128)
                    .ok_or_else(|| diag::failure("play", "missing_receipt"))?;
                let raw = clean(&value["url"], 2048)
                    .ok_or_else(|| diag::failure("play", "missing_media_location"))?;
                let url = if raw.starts_with("http://") || raw.starts_with("https://") {
                    Url::parse(&raw).map_err(|_| diag::failure("play", "invalid_media_location"))?
                } else {
                    Url::parse(BASE)
                        .map_err(|_| diag::failure("play", "invalid_media_location"))?
                        .join(&raw)
                        .map_err(|_| diag::failure("play", "invalid_media_location"))?
                };
                if !media_host(&url, "play_response") {
                    return Err(diag::failure("play", "unapproved_media_location"));
                }
                report(&rid).await;
                return Ok((url, rid));
            }
            StatusCode::UNAUTHORIZED if !refreshed => {
                *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
                *EXTERNAL.lock().unwrap_or_else(|e| e.into_inner()) = None;
                token = session().await?;
                refreshed = true;
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let delay = crate::retry_after::delay(response.headers(), SystemTime::now())
                    .unwrap_or(Duration::from_secs(30))
                    .min(Duration::from_secs(60));
                tokio::time::sleep(delay).await;
            }
            _ => return Err(diag::failure("play", "unexpected_http_status")),
        }
    }
}

/// Best-effort play report; its failure never blocks the download.
async fn report(rid: &str) {
    if let Ok(client) = client() {
        let _ = crate::transport::send(client.post(format!("{BASE}/v2/report/{rid}"))).await;
    }
}

pub(super) async fn stream(
    url: Url,
    path: &Path,
    progress: impl Fn(u64) -> bool,
) -> Result<(), MusicError> {
    let mut response = get(url, "stream").await?;
    let expected = response.content_length();
    crate::search_trace::event(
        "monochrome_stream_started",
        || serde_json::json!({"content_length": expected}),
    );
    if expected.is_some_and(|length| length == 0 || i64::try_from(length).is_err()) {
        return Err(diag::failure("stream", "invalid_content_length"));
    }
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| diag::io("stream_file_create", &error))?;
    let mut size = 0_u64;
    let mut signature = Vec::with_capacity(4);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| diag::transport("stream_read", &error))?
    {
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| diag::failure("stream", "size_overflow"))?;
        if i64::try_from(size).is_err() || !(1..=MAX_AUDIO).contains(&size) {
            return Err(diag::failure("stream", "size_out_of_bounds"));
        }
        if !progress(size) {
            return Err(diag::failure("stream", "progress_rejected"));
        }
        signature.extend_from_slice(&chunk[..chunk.len().min(4 - signature.len())]);
        output
            .write_all(&chunk)
            .map_err(|error| diag::io("stream_file_write", &error))?;
    }
    crate::search_trace::event("monochrome_stream_received", || {
        serde_json::json!({
            "received_bytes": size, "expected_bytes": expected, "flac_signature": signature == b"fLaC",
        })
    });
    if signature != b"fLaC" {
        return Err(diag::failure("stream", "invalid_audio_signature"));
    }
    if expected.is_some_and(|length| size != length) {
        return Err(diag::failure("stream", "content_length_mismatch"));
    }
    if !progress(size) {
        return Err(diag::failure("stream", "progress_rejected"));
    }
    output
        .flush()
        .map_err(|error| diag::io("stream_file_flush", &error))?;
    drop(output);
    Ok(())
}
