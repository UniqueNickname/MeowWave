//! Public-page adapters. Only stable song identifiers cross the catalog boundary.
use std::{
    future::Future,
    sync::Mutex,
    time::{Duration, Instant},
};

use reqwest::{header, Client, Response, StatusCode, Url};

use super::{ExternalTrack, MusicError, MusicProvider};
use crate::provider_registry::{diagnostics, DomainRole, ProviderId, HITMOS_MEDIA_HOSTS};

#[cfg(test)]
use crate::provider_registry::HITMOS_MIRRORS;
mod mirrors;
mod parse;
mod throttle;

// Called from a blocking worker, independently of Tauri.
fn block_on<T>(
    future: impl std::future::Future<Output = Result<T, MusicError>>,
) -> Result<T, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderUnavailable)?
        .block_on(future)
}

const PAGE_LIMIT: usize = 2 * 1024 * 1024;

fn secure(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
}

fn page_host(url: &Url) -> bool {
    secure(url) && url.host_str().is_some_and(crate::hitmos_policy::allowed)
}

fn numbered_host(host: &str, prefix: &str, suffix: &str) -> bool {
    host.strip_prefix(prefix)
        .and_then(|host| host.strip_suffix(suffix))
        .is_some_and(|number| {
            (1..=3).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

fn media_host(url: &Url) -> bool {
    secure(url)
        && url.host_str().is_some_and(|host| {
            HITMOS_MEDIA_HOSTS
                .iter()
                .any(|(prefix, suffix, _)| numbered_host(host, prefix, suffix))
        })
}

fn client(media: bool) -> Result<Client, MusicError> {
    Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(if media { 90 } else { 15 }))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            let allowed = if media {
                media_host(attempt.url())
            } else {
                page_host(attempt.url())
            };
            if allowed && attempt.previous().len() < 3 {
                attempt.follow()
            } else {
                eprintln!(
                    "meowwave: Hitmos redirect rejected: hops={}, allowed_host={}",
                    attempt.previous().len(),
                    allowed
                );
                attempt.error("unapproved provider redirect")
            }
        }))
        .user_agent("MeowWave/0.1")
        .build()
        .map_err(|_| MusicError::ProviderFailed)
}

async fn get(url: Url, media: bool) -> Result<Response, MusicError> {
    if !(if media {
        media_host(&url)
    } else {
        page_host(&url)
    }) {
        return Err(MusicError::ProviderFailed);
    }
    throttle::wait().await?;
    let request = client(media)?
        .get(url)
        .header(header::ACCEPT_LANGUAGE, "ru-RU,ru;q=0.9");
    let response = crate::transport::send(request).await.map_err(|error| {
        eprintln!(
            "meowwave: Hitmos request failed (connect={}, timeout={}, redirect={})",
            error.is_connect(),
            error.is_timeout(),
            error.is_redirect()
        );
        if error.is_timeout() {
            MusicError::ProviderTimeout
        } else {
            MusicError::ProviderFailed
        }
    })?;
    if let Some(host) = response.url().host_str() {
        crate::search_trace::event("hitmo_response", || {
            serde_json::json!({
                "host": host, "media": media, "status": response.status().as_u16()
            })
        });
        diagnostics::record(
            ProviderId::HitmosFm,
            if media {
                DomainRole::Media
            } else {
                DomainRole::Search
            },
            host,
        );
    }
    throttle::check(response.status(), response.headers())?;
    if response.status() != StatusCode::OK {
        eprintln!(
            "meowwave: Hitmos {} HTTP {}",
            if media { "audio" } else { "page" },
            response.status()
        );
        return Err(MusicError::ProviderFailed);
    }
    Ok(response)
}

async fn page(url: Url) -> Result<String, MusicError> {
    let mut response = get(url, false).await?;
    if response
        .content_length()
        .is_some_and(|length| length > PAGE_LIMIT as u64)
    {
        return Err(MusicError::ProviderFailed);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| MusicError::ProviderFailed)?
    {
        if chunk.len() > PAGE_LIMIT.saturating_sub(body.len()) {
            return Err(MusicError::ProviderFailed);
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).map_err(|_| MusicError::ProviderFailed)
}

struct Candidate {
    track: ExternalTrack,
    url: Url,
}

static RECENT: Mutex<Vec<(String, Url, Instant)>> = Mutex::new(Vec::new());

fn remember(candidates: &[Candidate]) {
    if let Ok(mut cache) = RECENT.lock() {
        cache.retain(|(_, _, time)| time.elapsed() < Duration::from_secs(120));
        for candidate in candidates {
            let key = format!(
                "{}:{}",
                candidate.track.provider.as_str(),
                candidate.track.external_id
            );
            cache.retain(|(previous, _, _)| previous != &key);
            cache.push((key, candidate.url.clone(), Instant::now()));
        }
        let excess = cache.len().saturating_sub(100);
        drop(cache.drain(..excess));
    }
}

pub(super) fn search(
    provider: MusicProvider,
    query: &str,
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    block_on(async {
        let changed = async {
            while current() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let candidates = tokio::select! {
            biased;
            _ = changed => return Err(MusicError::ProviderFailed),
            result = mirrors::lookup(provider, mirrors::Lookup::Search(query), page) => result?,
        };

        if candidates.is_empty() {
            eprintln!("meowwave: {provider:?}: no usable records in provider page");
        }
        remember(&candidates);
        Ok(candidates
            .into_iter()
            .filter(|candidate| media_host(&candidate.url))
            .take(10)
            .map(|candidate| candidate.track)
            .collect())
    })
}

async fn resolve(provider: MusicProvider, id: &str, title_hint: &str) -> Result<Url, MusicError> {
    if !provider.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    let key = format!("{}:{id}", provider.as_str());
    if crate::hitmos_policy::ordered().is_empty() {
        return Err(MusicError::ProviderUnavailable);
    }
    let recent = RECENT.lock().ok().and_then(|cache| {
        cache
            .iter()
            .find(|(candidate, _, time)| {
                candidate == &key && time.elapsed() < Duration::from_secs(120)
            })
            .map(|(_, url, _)| url.clone())
    });
    if let Some(url) = recent {
        return Ok(url);
    }
    resolve_uncached(provider, id, title_hint, page).await
}

async fn resolve_uncached<F>(
    provider: MusicProvider,
    id: &str,
    title_hint: &str,
    mut fetch: impl FnMut(Url) -> F,
) -> Result<Url, MusicError>
where
    F: Future<Output = Result<String, MusicError>>,
{
    match mirrors::lookup(provider, mirrors::Lookup::Song(id), &mut fetch).await {
        Ok(rows) => {
            if let Some(candidate) = rows.into_iter().next() {
                return Ok(candidate.url);
            }
        }
        Err(MusicError::DiscoveryBusy) => return Err(MusicError::DiscoveryBusy),
        Err(error) if title_hint.trim().is_empty() => return Err(error),
        Err(_) => {}
    }
    // Windows may rediscover the exact ID by title. Storage supplies no hint,
    // so it always stops after descriptor lookup and never issues a search.
    let hint: String = title_hint
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(200)
        .collect();
    if hint.is_empty() {
        return Err(MusicError::ProviderUnavailable);
    }
    mirrors::lookup(provider, mirrors::Lookup::ExactSearch(&hint, id), fetch)
        .await?
        .into_iter()
        .find(|candidate| candidate.track.external_id == id)
        .map(|candidate| candidate.url)
        .ok_or(MusicError::ProviderUnavailable)
}

fn mp3_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ID3") || (bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0)
}

fn audio_type(response: &Response) -> bool {
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default();
    matches!(
        content_type,
        "audio/mpeg" | "audio/mp3" | "application/octet-stream"
    )
}

pub(super) fn probe(
    provider: MusicProvider,
    id: &str,
    current: &impl Fn() -> bool,
) -> Result<(), MusicError> {
    block_on(async {
        let probe = async {
            let url = resolve(provider, id, "").await?;
            if !media_host(&url) {
                return Err(MusicError::ProviderFailed);
            }
            throttle::wait().await?;
            let request = client(true)?
                .get(url)
                .header(header::ACCEPT_LANGUAGE, "ru-RU,ru;q=0.9")
                .header(header::RANGE, "bytes=0-4095")
                .timeout(Duration::from_secs(10));
            let mut response = crate::transport::send(request)
            .await
            .map_err(|error| {
                eprintln!(
                    "meowwave: {provider:?} probe request failed (connect={}, timeout={}, redirect={})",
                    error.is_connect(), error.is_timeout(), error.is_redirect()
                );
                if error.is_timeout() {
                    MusicError::ProviderTimeout
                } else {
                    MusicError::ProviderFailed
                }
            })?;
            throttle::check(response.status(), response.headers())?;
            if !audio_type(&response) {
                eprintln!(
                    "meowwave: {provider:?} probe returned non-audio HTTP {}",
                    response.status()
                );
                return Err(MusicError::ProviderFailed);
            }
            let length = match response.status() {
                StatusCode::OK => response.content_length(),
                StatusCode::PARTIAL_CONTENT => response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| {
                        let range = value.strip_prefix("bytes 0-")?;
                        let (_, total) = range.split_once('/')?;
                        total.parse::<u64>().ok()
                    }),
                _ => None,
            };
            if !length.is_some_and(|size| size >= 3 && i64::try_from(size).is_ok()) {
                eprintln!(
                    "meowwave: {provider:?} probe rejected HTTP {} or invalid length",
                    response.status()
                );
                return Err(MusicError::ProviderFailed);
            }
            let mut signature = Vec::with_capacity(3);
            while signature.len() < 3 {
                let chunk = response
                    .chunk()
                    .await
                    .map_err(|_| MusicError::ProviderFailed)?
                    .ok_or(MusicError::ProviderFailed)?;
                signature.extend_from_slice(&chunk[..chunk.len().min(3 - signature.len())]);
            }
            if mp3_signature(&signature) {
                Ok(())
            } else {
                eprintln!("meowwave: {provider:?} probe rejected invalid MP3 signature");
                Err(MusicError::ProviderFailed)
            }
        };
        tokio::select! {
            biased;
            _ = crate::transport::canceled(current) => Err(MusicError::ProviderFailed),
            result = probe => result,
        }
    })
}

pub(super) fn prepare(
    provider: MusicProvider,
    id: &str,
    title_hint: &str,
    root: Option<&std::path::Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<super::PreparedAudio, MusicError> {
    use std::io::Write;

    block_on(async {
        if !progress(0) {
            return Err(MusicError::ProviderFailed);
        }
        let url = resolve(provider, id, title_hint).await?;
        let mut response = get(url, true).await?;
        if !audio_type(&response) {
            return Err(MusicError::ProviderFailed);
        }
        let expected = response.content_length();
        if expected.is_some_and(|length| length == 0 || i64::try_from(length).is_err()) {
            return Err(MusicError::ProviderFailed);
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("meowwave-hitmos-");
        let directory = match root {
            Some(root) => builder.tempdir_in(root),
            None => builder.tempdir(),
        }
        .map_err(|_| MusicError::ProviderFailed)?;
        let path = directory.path().join("audio.mp3");
        let mut output = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| MusicError::ProviderFailed)?;
        let mut size = 0_u64;
        let mut signature = Vec::with_capacity(3);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| MusicError::ProviderFailed)?
        {
            size = size
                .checked_add(chunk.len() as u64)
                .ok_or(MusicError::ProviderFailed)?;
            if i64::try_from(size).is_err()
                || expected.is_some_and(|length| size > length)
                || !progress(size)
            {
                return Err(MusicError::ProviderFailed);
            }
            signature.extend_from_slice(&chunk[..chunk.len().min(3 - signature.len())]);
            output
                .write_all(&chunk)
                .map_err(|_| MusicError::ProviderFailed)?;
        }
        if !mp3_signature(&signature)
            || expected.is_some_and(|length| size != length)
            || !progress(size)
        {
            return Err(MusicError::ProviderFailed);
        }
        output.flush().map_err(|_| MusicError::ProviderFailed)?;
        drop(output);
        Ok(super::PreparedAudio {
            path,
            directory,
            expected_duration_ms: None,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restricts_transport_and_encodes_search() {
        let url = mirrors::Lookup::Search("A & B # песня")
            .url(HITMOS_MIRRORS[0])
            .unwrap();
        assert_eq!(url.query_pairs().next().unwrap().1, "A & B # песня");
        assert!(page_host(&url));
        for raw in [
            "http://dwc1.hitmos.fm/a.mp3",
            "https://dwc1.hitmos.fm.evil.test/a.mp3",
            "https://u:p@dwc1.hitmos.fm/a.mp3",
            "https://127.0.0.1/a.mp3",
            "http://s4.deliciouspeaches.com/a.mp3",
            "https://s4.deliciouspeaches.com.evil.test/a.mp3",
            "https://u:p@s4.deliciouspeaches.com/a.mp3",
            "https://s4.deliciouspeaches.com:8443/a.mp3",
            "https://unrelated.deliciouspeaches.com/a.mp3",
        ] {
            assert!(!media_host(&Url::parse(raw).unwrap()));
        }
        assert!(media_host(
            &Url::parse("https://cdn12.deliciousoranges.com/a.mp3").unwrap()
        ));
        let observed = Url::parse("https://s4.deliciouspeaches.com/a.mp3").unwrap();
        assert!(!media_host(&observed));
        assert!(!page_host(&observed));
    }
}
