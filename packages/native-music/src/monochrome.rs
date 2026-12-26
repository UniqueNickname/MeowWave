use crate::{
    provider_registry::{diagnostics, DomainRole, ProviderId},
    ExternalTrack, MusicError, MusicProvider, PreparedAudio,
};
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Mutex, TryLockError},
    time::{Duration, Instant},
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

mod diag;
mod media_transport;
mod session;
use media_transport::{play, stream};
use session::{cached_session, session, CHALLENGE, EXTERNAL, SESSION};
pub use session::{exchange_challenge, set_challenge, set_session};

fn lock() -> Result<std::sync::MutexGuard<'static, ()>, MusicError> {
    match WORK.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => {
            Err(diag::error("adapter", "busy", MusicError::DiscoveryBusy))
        }
        Err(TryLockError::Poisoned(_)) => Err(diag::failure("adapter", "lock_poisoned")),
    }
}

fn block_on<T>(
    future: impl std::future::Future<Output = Result<T, MusicError>>,
) -> Result<T, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| {
            diag::error(
                "adapter",
                "runtime_create_failed",
                MusicError::ProviderUnavailable,
            )
        })?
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
    if cached_session(&EXTERNAL).is_some() {
        return Ok(());
    }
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

// Keep the pre-existing media-host admission rule exactly as restrictive.
fn media_location_rejection(url: &Url) -> Option<&'static str> {
    if url.scheme() != "https" {
        Some("non_https_scheme")
    } else if !url.username().is_empty() {
        Some("username_present")
    } else if url.password().is_some() {
        Some("password_present")
    } else if url.port().is_some() {
        Some("non_default_port")
    } else if url.fragment().is_some() {
        Some("fragment_present")
    } else if !url.host_str().is_some_and(|host| {
        host == HOST || host.ends_with(".monochrome.st") || host.ends_with("jukebox.work")
    }) {
        Some(if url.host_str().is_some() {
            "host_not_allowlisted"
        } else {
            "missing_host"
        })
    } else {
        None
    }
}

fn media_host(url: &Url, phase: &'static str) -> bool {
    if let Some(reason) = media_location_rejection(url) {
        diag::media_location_rejected(phase, reason, url);
        false
    } else {
        true
    }
}

fn client() -> Result<Client, MusicError> {
    Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if !media_host(attempt.url(), "redirect") {
                attempt.error("unapproved provider redirect")
            } else if attempt.previous().len() >= 3 {
                diag::media_location_rejected("redirect", "redirect_limit", attempt.url());
                attempt.error("unapproved provider redirect")
            } else {
                attempt.follow()
            }
        }))
        .user_agent("MeowWave/0.1")
        .build()
        .map_err(|_| diag::failure("adapter", "http_client_setup_failed"))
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
        .map_err(|_| diag::failure("tagging", "write_tags_failed"))
}

fn verify(path: &Path, c: &Candidate) -> Result<(), MusicError> {
    let open = || std::fs::File::open(path).map_err(|error| diag::io("verification_open", &error));
    let audio = crate::audio_quality::measure(open()?)
        .ok_or_else(|| diag::failure("verification", "media_measurement_failed"))?;
    if audio.codec != "flac" || audio.container != "flac" {
        return Err(diag::failure("verification", "unexpected_audio_format"));
    }
    let tags = crate::local_audio_scan::read_layout_tags(open()?)
        .ok_or_else(|| diag::failure("verification", "read_tags_failed"))?;
    let actual = ExternalTrack {
        provider: MusicProvider::Monochrome,
        external_id: c.track.external_id.clone(),
        title: tags
            .title
            .ok_or_else(|| diag::failure("verification", "missing_title_tag"))?,
        channel: None,
        artists: tags.artists,
        duration_ms: tags.duration_ms,
    };
    let expected_ms = c
        .track
        .duration_ms
        .ok_or_else(|| diag::failure("verification", "missing_expected_duration"))?;
    let matched =
        crate::matching::matches_track(&c.track.artists[0], &c.track.title, expected_ms, &actual);
    let isrc_mismatch = c
        .isrc
        .as_ref()
        .is_some_and(|expected| tags.isrc.as_ref().is_some_and(|actual| actual != expected));
    crate::search_trace::event("monochrome_verification", || {
        serde_json::json!({
            "expected_ms": expected_ms, "actual_ms": actual.duration_ms,
            "duration_matches": actual.duration_ms.is_some_and(|ms| crate::matching::duration_matches(expected_ms, ms)),
            "matched": matched, "isrc_mismatch": isrc_mismatch,
        })
    });
    if !matched {
        return Err(diag::failure("verification", "recording_mismatch"));
    }
    if isrc_mismatch {
        return Err(diag::failure("verification", "isrc_mismatch"));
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
            .map_err(|_| diag::failure("search", "request_setup_failed"))?;
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("limit", "12");
        let response = crate::transport::send(client()?.get(url))
            .await
            .map_err(|error| diag::transport("search", &error))?;
        if let Some(host) = response.url().host_str() {
            diagnostics::record(ProviderId::Monochrome, DomainRole::Search, host);
        }
        diag::http("search", response.status());
        if response.status() != StatusCode::OK {
            return Err(diag::failure("search", "unexpected_http_status"));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|_| diag::failure("search", "invalid_response_json"))?;
        let tracks = value["tracks"]
            .as_array()
            .ok_or_else(|| diag::failure("search", "missing_tracks_array"))?;
        let mut candidates = vec![];
        for item in tracks.iter().take(SEARCH_LIMIT) {
            if !current() {
                return Err(diag::failure("search", "cancelled"));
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
    let c = candidate(id).ok_or_else(|| {
        diag::error(
            "prepare",
            "candidate_cache_missing",
            MusicError::ProviderUnavailable,
        )
    })?;
    block_on(async {
        if !progress(0) {
            return Err(diag::failure("prepare", "progress_rejected"));
        }
        let temp = tempfile::Builder::new()
            .prefix("monochrome-")
            .tempdir_in(directory)
            .map_err(|error| diag::io("prepare_temporary_directory", &error))?;
        let path = temp.path().join("audio.flac");
        let mut failed: Option<String> = None;
        let mut last = MusicError::ProviderFailed;
        for attempt in 1..=3 {
            crate::search_trace::event(
                "monochrome_attempt_started",
                || serde_json::json!({"attempt": attempt}),
            );
            if !progress(0) {
                return Err(diag::failure("prepare", "progress_rejected"));
            }
            let (url, rid) = match play(&c.track.external_id, failed.as_deref()).await {
                Ok(result) => result,
                Err(error) => {
                    diag::attempt(attempt, "play", Some(error));
                    last = error;
                    failed = None;
                    continue;
                }
            };
            match stream(url, &path, &progress).await {
                Ok(()) => {
                    if tag(&path, &c).is_ok() && verify(&path, &c).is_ok() {
                        let size = std::fs::metadata(&path)
                            .map_err(|error| diag::io("prepare_file_metadata", &error))?
                            .len();
                        if progress(size) {
                            diag::attempt(attempt, "verified", None);
                            return Ok(PreparedAudio {
                                path,
                                directory: temp,
                                expected_duration_ms: c.track.duration_ms,
                            });
                        }
                        diag::failure("prepare", "progress_rejected");
                    }
                    last = MusicError::ProviderFailed;
                    diag::attempt(attempt, "verification", Some(last));
                }
                Err(error) => {
                    diag::attempt(attempt, "stream", Some(error));
                    last = error;
                }
            }
            failed = Some(rid);
            let _ = std::fs::remove_file(&path);
        }
        Err(last)
    })
}

#[cfg(test)]
mod tests;
