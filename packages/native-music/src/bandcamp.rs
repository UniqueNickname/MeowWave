//! Resolve ephemeral playback and free-download offers independently.
mod download;
mod parse;
mod search;
pub use parse::{attribute, entities};

use crate::provider_registry::{diagnostics, DomainRole, ProviderId};
use crate::{ExternalTrack, MusicError, PreparedAudio};
use reqwest::{header, Client, Response, StatusCode, Url};
use std::{
    future::Future,
    io::Write,
    sync::Mutex,
    time::{Duration, Instant},
};

const HOME: &str = "https://bandcamp.com/api/bcsearch_public_api/1/autocomplete_elastic";
const PAGE_LIMIT: usize = 3 * 1024 * 1024;
const MEDIA_LIMIT: usize = 64 * 1024 * 1024;
static NEXT: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) fn valid_id(id: &str) -> bool {
    parse::descriptor(id).is_some()
}

fn run<T>(work: impl Future<Output = Result<T, MusicError>>) -> Result<T, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderUnavailable)?
        .block_on(work)
}

async fn sleep_for_turn(current: &impl Fn() -> bool) -> Result<(), MusicError> {
    let delay = {
        let mut next = NEXT.lock().map_err(|_| MusicError::ProviderFailed)?;
        let now = Instant::now();
        let start = next.unwrap_or(now).max(now);
        let delay = start - now;
        if delay > Duration::from_secs(8) {
            return Err(MusicError::DiscoveryBusy);
        }
        *next = Some(start + Duration::from_millis(750));
        delay
    };
    tokio::time::sleep(delay).await;
    current().then_some(()).ok_or(MusicError::ProviderFailed)
}

// One reqwest client per native operation shares its connection pool across
// autocomplete, candidate pages, and media. Keep it on the same Tokio runtime.
fn client() -> Result<Client, MusicError> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .user_agent("MeowWave/0.1")
        .build()
        .map_err(|_| MusicError::ProviderFailed)
}

async fn request(
    client: &Client,
    url: Url,
    body: Option<serde_json::Value>,
    media: bool,
    current: &impl Fn() -> bool,
) -> Result<Response, MusicError> {
    if !(if media {
        parse::media_url(&url) || download::media(&url)
    } else {
        url.as_str() == HOME || parse::canonical_key(&url).is_some() || download::endpoint(&url)
    }) {
        return Err(MusicError::ProviderUnavailable);
    }
    let stage = if media {
        if download::media(&url) {
            "file"
        } else {
            "stream"
        }
    } else if url.as_str() == HOME {
        "autocomplete"
    } else if url.path() == "/download" {
        "free_page"
    } else if url.path() == "/statdownload/track" {
        "file_status"
    } else {
        "track"
    };
    let retryable = !media && body.is_none();
    for attempt in 0..=1 {
        sleep_for_turn(current).await?;
        crate::search_trace::event("bandcamp_request", || serde_json::json!({"stage":stage}));
        let request = match &body {
            Some(data) => client.post(url.clone()).json(data),
            None => client.get(url.clone()),
        };
        let request = request.timeout(Duration::from_secs(if media { 45 } else { 15 }));
        let canceled = async {
            while current() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let started = Instant::now();
        let response = tokio::select! {
            biased;
            _ = canceled => return Err(MusicError::ProviderFailed),
            response = request.send() => response,
        }.map_err(|e| {
            crate::search_trace::event("bandcamp_transport_error", || {
                serde_json::json!({"connect": e.is_connect(), "timeout": e.is_timeout(), "stage": stage})
            });
            if e.is_timeout() {
                MusicError::ProviderTimeout
            } else {
                MusicError::ProviderFailed
            }
        });
        let retry = retryable
            && attempt == 0
            && match &response {
                Err(MusicError::ProviderTimeout) => true,
                Ok(value) => {
                    transient(value.status()) && !value.headers().contains_key(header::RETRY_AFTER)
                }
                _ => false,
            };
        if retry && current() {
            crate::search_trace::event(
                "bandcamp_retry",
                || serde_json::json!({"stage":stage,"status":response.ok().map(|r|r.status().as_u16())}),
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        }
        let response = response?;
        if let Some(host) = response.url().host_str() {
            diagnostics::record(
                ProviderId::Bandcamp,
                if media {
                    DomainRole::Media
                } else if response.url().as_str() == HOME {
                    DomainRole::Search
                } else {
                    DomainRole::Descriptor
                },
                host,
            );
        }
        crate::search_trace::event(
            if response.status().is_success() {
                "bandcamp_response"
            } else {
                "bandcamp_http_error"
            },
            || serde_json::json!({"status":response.status().as_u16(),"stage":stage,"elapsed_ms":started.elapsed().as_millis()}),
        );
        return match response.status() {
            StatusCode::OK if current() => Ok(response),
            StatusCode::TOO_MANY_REQUESTS => {
                let seconds = response
                    .headers()
                    .get(header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(30)
                    .clamp(15, 300);
                if let Ok(mut next) = NEXT.lock() {
                    *next = Some(Instant::now() + Duration::from_secs(seconds));
                }
                Err(MusicError::DiscoveryBusy)
            }
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => {
                Err(MusicError::ProviderUnavailable)
            }
            _ => Err(MusicError::ProviderFailed),
        };
    }
    Err(MusicError::ProviderFailed)
}

fn transient(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    )
}

async fn bounded(
    mut response: Response,
    limit: usize,
    current: &impl Fn() -> bool,
) -> Result<Vec<u8>, MusicError> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(MusicError::ProviderFailed);
    }
    let mut bytes = Vec::new();
    while current() {
        match response.chunk().await.map_err(|e| {
            if e.is_timeout() {
                MusicError::ProviderTimeout
            } else {
                MusicError::ProviderFailed
            }
        })? {
            None => return Ok(bytes),
            Some(chunk) if chunk.len() <= limit.saturating_sub(bytes.len()) => {
                bytes.extend_from_slice(&chunk)
            }
            _ => return Err(MusicError::ProviderFailed),
        }
    }
    Err(MusicError::ProviderFailed)
}

async fn resolve(
    client: &Client,
    key: &str,
    id: Option<u64>,
    current: &impl Fn() -> bool,
) -> Result<parse::Playable, MusicError> {
    let url = parse::page_url(key).ok_or(MusicError::InvalidQuery)?;
    let response = request(client, url, None, false, current).await?;
    let html = bounded(response, PAGE_LIMIT, current).await?;
    parse::detail(
        key,
        id,
        std::str::from_utf8(&html).map_err(|_| MusicError::ProviderFailed)?,
    )
}

pub(super) fn search(
    query: &str,
    titles: &[String],
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 200 || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    run(async {
        let client = client()?;
        if let Ok(url) = Url::parse(query) {
            let route = parse::canonical_key(&url).ok_or(MusicError::InvalidQuery)?;
            return Ok(vec![resolve(&client, &route, None, &current).await?.track]);
        }
        if let Some((id, route)) = parse::descriptor(query) {
            return Ok(vec![
                resolve(&client, route, Some(id), &current).await?.track,
            ]);
        }
        let choices = search::choices(&client, query, titles, &current).await?;
        let mut results = Vec::new();
        let mut failure = None;
        for (key, id) in choices.into_iter().take(5) {
            if !current() {
                return Err(MusicError::ProviderFailed);
            }
            match resolve(&client, &key, Some(id), &current).await {
                Ok(playable) => results.push(playable.track),
                Err(MusicError::DiscoveryBusy) => {
                    failure = Some(MusicError::DiscoveryBusy);
                    break;
                }
                Err(MusicError::ProviderUnavailable) => (),
                Err(e) => failure = Some(e),
            }
        }
        if results.is_empty() {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        Ok(results)
    })
}

pub(super) fn probe(id: &str) -> Result<(), MusicError> {
    let (number, route) = parse::descriptor(id).ok_or(MusicError::InvalidQuery)?;
    run(async {
        let client = client()?;
        resolve(&client, route, Some(number), &|| true)
            .await
            .map(|_| ())
    })
}

pub(super) fn probe_download(id: &str) -> Result<(), MusicError> {
    let (number, route) = parse::descriptor(id).ok_or(MusicError::InvalidQuery)?;
    run(async {
        let client = client()?;
        let resolved = resolve(&client, route, Some(number), &|| true).await?;
        download::resolve(&client, resolved.free_page, number, route, &|| true)
            .await
            .map(|_| ())
    })
}

pub(super) fn prepare(
    id: &str,
    root: Option<&std::path::Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    run(async {
        let client = client()?;
        let current = || progress(0);
        let (number, route) = parse::descriptor(id).ok_or(MusicError::InvalidQuery)?;
        let resolved = resolve(&client, route, Some(number), &current).await?;
        let expected_duration_ms = resolved.track.duration_ms;
        let media = if root.is_some() {
            download::resolve(&client, resolved.free_page, number, route, &current).await?
        } else {
            resolved.stream
        };
        let mut response = request(&client, media, None, true, &current).await?;
        let mime = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|x| x.to_str().ok())
            .and_then(|x| x.split(';').next());
        if !matches!(
            mime,
            Some("audio/mpeg" | "audio/mp3" | "application/octet-stream")
        ) || response
            .content_length()
            .is_some_and(|len| len > MEDIA_LIMIT as u64)
        {
            return Err(MusicError::ProviderUnavailable);
        }
        let directory = match root {
            Some(root) => tempfile::tempdir_in(root),
            None => tempfile::tempdir(),
        }
        .map_err(|_| MusicError::ProviderFailed)?;
        let path = directory.path().join("audio.mp3");
        let mut file = std::fs::File::create(&path).map_err(|_| MusicError::ProviderFailed)?;
        let mut size = 0usize;
        let mut signature = Vec::with_capacity(3);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| MusicError::ProviderFailed)?
        {
            size = size
                .checked_add(chunk.len())
                .filter(|size| *size <= MEDIA_LIMIT)
                .ok_or(MusicError::ProviderFailed)?;
            if !progress(size as u64) {
                return Err(MusicError::ProviderFailed);
            }
            signature.extend_from_slice(&chunk[..chunk.len().min(3 - signature.len())]);
            file.write_all(&chunk)
                .map_err(|_| MusicError::ProviderFailed)?;
        }
        if !progress(size as u64)
            || size < 1024
            || signature.len() < 3
            || !(signature.starts_with(b"ID3")
                || signature[0] == 0xff && signature[1] & 0xe0 == 0xe0)
        {
            return Err(MusicError::ProviderUnavailable);
        }
        drop(file);
        Ok(PreparedAudio {
            path,
            directory,
            expected_duration_ms,
        })
    })
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn retries_are_limited_to_gateway_and_availability_failures() {
        for code in [403, 429, 302, 401, 404] {
            assert!(!transient(StatusCode::from_u16(code).unwrap()));
        }
        for code in [502, 503, 504] {
            assert!(transient(StatusCode::from_u16(code).unwrap()));
        }
    }

    #[test]
    fn canceled_operations_and_unapproved_hosts_do_not_dispatch() {
        let result = run(async {
            let client = client()?;
            let url = Url::parse(HOME).unwrap();
            assert!(matches!(
                request(&client, url, None, false, &|| false).await,
                Err(MusicError::ProviderFailed)
            ));
            let unapproved = Url::parse("https://not-bandcamp.example/track/a").unwrap();
            assert!(matches!(
                request(&client, unapproved, None, false, &|| true).await,
                Err(MusicError::ProviderUnavailable)
            ));
            Ok(())
        });
        assert!(result.is_ok());
    }
}
