//! Monochrome conductor adapter: catalog search and lossless FLAC download.
//! Search and play share one conductor namespace (`x:` track ids); the apiv2
//! catalogue stays metadata-only and issues the Turnstile session.
//! Download-only, like Flacora.
use crate::{
    provider_registry::{diagnostics, DomainRole, ProviderId},
    ExternalTrack, MusicError, MusicProvider, PreparedAudio,
};
use reqwest::{Client, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::Write,
    path::Path,
    sync::{Mutex, TryLockError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub const HOST: &str = "conductor.monochrome.st";
const BASE: &str = "https://conductor.monochrome.st";
/// Conductor's `/session` rejects valid tokens (403); the session is issued by apiv2.
const APIV2: &str = "https://apiv2.monochrome.st";
const MAX_AUDIO: u64 = 512 * 1024 * 1024;
const SEARCH_TTL: Duration = Duration::from_secs(600);
const SEARCH_LIMIT: usize = 12;

#[derive(Clone)]
struct Candidate {
    track: ExternalTrack,
    isrc: Option<String>,
}

static CACHE: Mutex<VecDeque<(Candidate, Instant)>> = Mutex::new(VecDeque::new());
static WORK: Mutex<()> = Mutex::new(());
/// In-memory Turnstile session: value plus its local expiry instant.
static SESSION: Mutex<Option<(String, Instant)>> = Mutex::new(None);
type ChallengeHook = Box<dyn Fn() -> Result<String, MusicError> + Send + Sync>;
/// Client-registered challenge overlay; returns the Cloudflare Turnstile token.
static CHALLENGE: Mutex<Option<ChallengeHook>> = Mutex::new(None);

/// Register the challenge hook once at startup; no hook means the provider
/// can never authenticate and reports `ProviderAuthenticationRequired`.
pub fn set_challenge(hook: impl Fn() -> Result<String, MusicError> + Send + Sync + 'static) {
    *CHALLENGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(hook));
}

fn lock() -> Result<std::sync::MutexGuard<'static, ()>, MusicError> {
    match WORK.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => Err(MusicError::DiscoveryBusy),
        Err(TryLockError::Poisoned(_)) => Err(MusicError::ProviderFailed),
    }
}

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

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 45
        && id.starts_with("x:")
        && id[2..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn candidate(id: &str) -> Option<Candidate> {
    if !valid_id(id) {
        return None;
    }
    let mut cache = CACHE.lock().ok()?;
    cache.retain(|(_, t)| t.elapsed() < SEARCH_TTL);
    cache
        .iter()
        .find(|(c, _)| c.track.external_id == id)
        .map(|(c, _)| c.clone())
}

pub(super) fn probe_download(id: &str) -> Result<(), MusicError> {
    candidate(id).ok_or(MusicError::ProviderUnavailable)?;
    match CHALLENGE.lock() {
        Ok(guard) if guard.is_some() => Ok(()),
        _ => Err(MusicError::ProviderAuthenticationRequired),
    }
}

fn clean(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

fn isrc(value: &Value) -> Option<String> {
    let s = value.as_str()?.replace('-', "").to_ascii_uppercase();
    (s.len() == 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(s)
}

fn cache_candidates(candidates: Vec<Candidate>) -> Vec<ExternalTrack> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(_, t)| t.elapsed() < SEARCH_TTL);
    let mut tracks = vec![];
    for c in candidates {
        cache.retain(|(old, _)| old.track.external_id != c.track.external_id);
        tracks.push(c.track.clone());
        cache.push_back((c, Instant::now()));
        while cache.len() > 400 {
            cache.pop_front();
        }
    }
    tracks
}

fn build_candidate(item: &Value, titles: &[String]) -> Option<Candidate> {
    if item["playable"] != true {
        return None;
    }
    let id = item["trackId"].as_str()?;
    if !valid_id(id) {
        return None;
    }
    let title = clean(&item["title"], 300)?;
    if !titles.is_empty()
        && !titles.iter().any(|expected| {
            crate::matching::equivalent(expected, &title)
                && crate::matching::versions_compatible(expected, &title)
        })
    {
        return None;
    }
    let artists: Vec<String> = item["artistNames"]
        .as_array()?
        .iter()
        .filter_map(|name| clean(name, 128))
        .take(8)
        .collect();
    if artists.is_empty() {
        return None;
    }
    let duration_ms = item["duration"]
        .as_u64()
        .filter(|d| (1000..=1_200_000).contains(d))?;
    Some(Candidate {
        track: ExternalTrack {
            provider: MusicProvider::Monochrome,
            external_id: id.to_owned(),
            title,
            channel: None,
            artists,
            duration_ms: Some(duration_ms),
        },
        isrc: isrc(&item["isrc"]),
    })
}

fn media_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none()
        && url
            .host_str()
            .is_some_and(|host| host == HOST || host.ends_with(".monochrome.st"))
}

fn client() -> Result<Client, MusicError> {
    Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if media_host(attempt.url()) && attempt.previous().len() < 3 {
                attempt.follow()
            } else {
                attempt.error("unapproved provider redirect")
            }
        }))
        .user_agent("MeowWave/0.1")
        .build()
        .map_err(|_| MusicError::ProviderFailed)
}

async fn get(url: Url) -> Result<reqwest::Response, MusicError> {
    if !media_host(&url) {
        return Err(MusicError::ProviderFailed);
    }
    let response = crate::transport::send(client()?.get(url))
        .await
        .map_err(|_| MusicError::ProviderFailed)?;
    if let Some(host) = response.url().host_str() {
        diagnostics::record(ProviderId::Monochrome, DomainRole::Media, host);
    }
    Ok(response)
}

/// Session expiry from the apiv2 `expires` field.
fn expiry(expires: Option<&Value>) -> Instant {
    const FALLBACK: Duration = Duration::from_secs(600);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    // shortcut: apiv2 confirmed to return unix seconds; >1e12 guards a future ms switch.
    let millis = match expires.and_then(Value::as_u64) {
        Some(value) if value > 1_000_000_000_000 => value.saturating_sub(now_ms),
        Some(value) => value.saturating_mul(1000).saturating_sub(now_ms),
        None => FALLBACK.as_millis() as u64,
    };
    Instant::now() + Duration::from_millis(millis.max(1_000))
}

async fn session() -> Result<String, MusicError> {
    if let Some((token, expires)) = SESSION.lock().ok().and_then(|s| s.clone()) {
        if Instant::now() < expires {
            return Ok(token);
        }
    }
    let token = match CHALLENGE.lock() {
        Ok(guard) => guard
            .as_ref()
            .ok_or(MusicError::ProviderAuthenticationRequired)?(),
        Err(_) => return Err(MusicError::ProviderFailed),
    };
    let response = crate::transport::send(
        client()?
            .post(format!("{APIV2}/session"))
            .json(&json!({"token": token})),
    )
    .await
    .map_err(|_| MusicError::ProviderFailed)?;
    match response.status() {
        StatusCode::OK => {
            let value: Value = response
                .json()
                .await
                .map_err(|_| MusicError::ProviderFailed)?;
            let session = clean(&value["session"], 512).ok_or(MusicError::ProviderFailed)?;
            let expires = expiry(value.get("expires"));
            *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = Some((session.clone(), expires));
            Ok(session)
        }
        StatusCode::FORBIDDEN => Err(MusicError::ProviderAuthenticationRequired),
        _ => Err(MusicError::ProviderFailed),
    }
}

async fn play(id: &str, failed: Option<&str>) -> Result<(Url, String), MusicError> {
    let mut token = session().await?;
    let mut refreshed = false;
    let mut attempts = 0;
    loop {
        attempts += 1;
        if attempts > 3 {
            return Err(MusicError::ProviderFailed);
        }
        let mut url = Url::parse(&format!("{BASE}/v2/play/{}", id))
            .map_err(|_| MusicError::ProviderFailed)?;
        url.query_pairs_mut()
            .append_pair("q", "lossless")
            .append_pair("s", &token);
        if let Some(rid) = failed {
            url.query_pairs_mut().append_pair("failed", rid);
        }
        let response = get(url).await?;
        match response.status() {
            StatusCode::OK => {
                let value: Value = response
                    .json()
                    .await
                    .map_err(|_| MusicError::ProviderFailed)?;
                let rid = clean(&value["rid"], 128).ok_or(MusicError::ProviderFailed)?;
                let raw = clean(&value["url"], 2048).ok_or(MusicError::ProviderFailed)?;
                let url = if raw.starts_with("http://") || raw.starts_with("https://") {
                    Url::parse(&raw).map_err(|_| MusicError::ProviderFailed)?
                } else {
                    Url::parse(BASE)
                        .map_err(|_| MusicError::ProviderFailed)?
                        .join(&raw)
                        .map_err(|_| MusicError::ProviderFailed)?
                };
                if !media_host(&url) {
                    return Err(MusicError::ProviderFailed);
                }
                report(&rid).await;
                return Ok((url, rid));
            }
            StatusCode::UNAUTHORIZED if !refreshed => {
                *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
                token = session().await?;
                refreshed = true;
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let delay = crate::retry_after::delay(response.headers(), SystemTime::now())
                    .unwrap_or(Duration::from_secs(30))
                    .min(Duration::from_secs(60));
                tokio::time::sleep(delay).await;
            }
            _ => return Err(MusicError::ProviderFailed),
        }
    }
}

/// Best-effort play report; its failure never blocks the download.
async fn report(rid: &str) {
    if let Ok(client) = client() {
        let _ = crate::transport::send(client.post(format!("{BASE}/v2/report/{rid}"))).await;
    }
}

async fn stream(url: Url, path: &Path, progress: impl Fn(u64) -> bool) -> Result<(), MusicError> {
    let mut response = get(url).await?;
    let expected = response.content_length();
    if expected.is_some_and(|length| length == 0 || i64::try_from(length).is_err()) {
        return Err(MusicError::ProviderFailed);
    }
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| MusicError::ProviderFailed)?;
    let mut size = 0_u64;
    let mut signature = Vec::with_capacity(4);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| MusicError::ProviderFailed)?
    {
        size = size
            .checked_add(chunk.len() as u64)
            .ok_or(MusicError::ProviderFailed)?;
        if i64::try_from(size).is_err() || !(1..=MAX_AUDIO).contains(&size) || !progress(size) {
            return Err(MusicError::ProviderFailed);
        }
        signature.extend_from_slice(&chunk[..chunk.len().min(4 - signature.len())]);
        output
            .write_all(&chunk)
            .map_err(|_| MusicError::ProviderFailed)?;
    }
    if signature != b"fLaC" || expected.is_some_and(|length| size != length) || !progress(size) {
        return Err(MusicError::ProviderFailed);
    }
    output.flush().map_err(|_| MusicError::ProviderFailed)?;
    drop(output);
    Ok(())
}

/// The play stream arrives without Vorbis comments, so write the catalog
/// metadata into the file; the local scan and `verify()` both read it back.
fn tag(path: &Path, c: &Candidate) -> Result<(), MusicError> {
    use lofty::config::WriteOptions;
    use lofty::tag::{Accessor, ItemKey, Tag, TagExt, TagType};
    let mut tag = Tag::new(TagType::VorbisComments);
    tag.set_title(c.track.title.clone());
    for artist in &c.track.artists {
        tag.insert_text(ItemKey::TrackArtist, artist.clone());
    }
    if let Some(isrc) = &c.isrc {
        tag.insert_text(ItemKey::Isrc, isrc.clone());
    }
    tag.save_to_path(path, WriteOptions::default())
        .map_err(|_| MusicError::ProviderFailed)
}

fn verify(path: &Path, c: &Candidate) -> Result<(), MusicError> {
    let open = || std::fs::File::open(path).map_err(|_| MusicError::ProviderFailed);
    let audio = crate::audio_quality::measure(open()?).ok_or(MusicError::ProviderFailed)?;
    if audio.codec != "flac" || audio.container != "flac" {
        return Err(MusicError::ProviderFailed);
    }
    let tags =
        crate::local_audio_scan::read_layout_tags(open()?).ok_or(MusicError::ProviderFailed)?;
    let actual = ExternalTrack {
        provider: MusicProvider::Monochrome,
        external_id: c.track.external_id.clone(),
        title: tags.title.ok_or(MusicError::ProviderFailed)?,
        channel: None,
        artists: tags.artists,
        duration_ms: tags.duration_ms,
    };
    if !crate::matching::matches_track(
        &c.track.artists[0],
        &c.track.title,
        c.track.duration_ms.ok_or(MusicError::ProviderFailed)?,
        &actual,
    ) || c
        .isrc
        .as_ref()
        .is_some_and(|expected| tags.isrc.as_ref().is_some_and(|actual| actual != expected))
    {
        return Err(MusicError::ProviderFailed);
    }
    Ok(())
}

pub(super) fn search(
    query: &str,
    titles: &[String],
    current: &impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    if query.trim().is_empty() || query.chars().count() > 200 || query.chars().any(char::is_control)
    {
        return Err(MusicError::InvalidQuery);
    }
    let _guard = lock()?;
    block_on(async {
        let mut url = Url::parse(&format!("{BASE}/catalog/search/tracks"))
            .map_err(|_| MusicError::ProviderFailed)?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", "12");
        let response = crate::transport::send(client()?.get(url))
            .await
            .map_err(|_| MusicError::ProviderFailed)?;
        if let Some(host) = response.url().host_str() {
            diagnostics::record(ProviderId::Monochrome, DomainRole::Search, host);
        }
        if response.status() != StatusCode::OK {
            return Err(MusicError::ProviderFailed);
        }
        let value: Value = response
            .json()
            .await
            .map_err(|_| MusicError::ProviderFailed)?;
        let tracks = value["tracks"]
            .as_array()
            .ok_or(MusicError::ProviderFailed)?;
        let mut candidates = vec![];
        for item in tracks.iter().take(SEARCH_LIMIT) {
            if !current() {
                return Err(MusicError::ProviderFailed);
            }
            if let Some(c) = build_candidate(item, titles) {
                candidates.push(c);
            }
        }
        candidates.dedup_by(|a, b| a.track.external_id == b.track.external_id);
        Ok(cache_candidates(candidates))
    })
}

pub(super) fn prepare(
    id: &str,
    directory: &Path,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let _guard = lock()?;
    let c = candidate(id).ok_or(MusicError::ProviderUnavailable)?;
    block_on(async {
        if !progress(0) {
            return Err(MusicError::ProviderFailed);
        }
        let temp = tempfile::Builder::new()
            .prefix("monochrome-")
            .tempdir_in(directory)
            .map_err(|_| MusicError::ProviderFailed)?;
        let path = temp.path().join("audio.flac");
        let mut failed: Option<String> = None;
        let mut last = MusicError::ProviderFailed;
        for _ in 0..3 {
            if !progress(0) {
                return Err(MusicError::ProviderFailed);
            }
            let (url, rid) = match play(&c.track.external_id, failed.as_deref()).await {
                Ok(result) => result,
                Err(error) => {
                    last = error;
                    failed = None;
                    continue;
                }
            };
            match stream(url, &path, &progress).await {
                Ok(()) => {
                    if tag(&path, &c).is_ok()
                        && verify(&path, &c).is_ok()
                        && progress(
                            std::fs::metadata(&path)
                                .map_err(|_| MusicError::ProviderFailed)?
                                .len(),
                        )
                    {
                        return Ok(PreparedAudio {
                            path,
                            directory: temp,
                            expected_duration_ms: c.track.duration_ms,
                        });
                    }
                    last = MusicError::ProviderFailed;
                }
                Err(error) => last = error,
            }
            failed = Some(rid);
            let _ = std::fs::remove_file(&path);
        }
        Err(last)
    })
}

#[cfg(test)]
mod tests;
