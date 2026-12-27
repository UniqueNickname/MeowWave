//! Flacora extension protocol for user-installed, authorized local packages.
//! No remote package fetching, service credentials, or browser automation.
use crate::{ExternalTrack, MusicError, MusicProvider, PreparedAudio};
use manifest::{track_url, Config};
use reqwest::Url;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Mutex, TryLockError},
    time::{Duration, Instant},
};

mod manifest;
mod metadata;
mod process;
mod validation;
use validation::{selected_file, verify};
#[cfg(test)]
mod tests;

const MAX_AUDIO: u64 = 512 * 1024 * 1024;
const SEARCH_LIMIT: Duration = Duration::from_secs(45);
#[derive(Clone)]
struct Candidate {
    track: ExternalTrack,
    urls: Vec<Url>,
    quality: u64,
    isrc: Option<String>,
}
static CACHE: Mutex<VecDeque<(Candidate, Instant)>> = Mutex::new(VecDeque::new());
static EXTENSION_WORK: Mutex<()> = Mutex::new(());
fn lock() -> Result<std::sync::MutexGuard<'static, ()>, MusicError> {
    match EXTENSION_WORK.try_lock() {
        Ok(guard) => Ok(guard),
        Err(TryLockError::WouldBlock) => Err(MusicError::DiscoveryBusy),
        Err(TryLockError::Poisoned(_)) => Err(MusicError::ProviderFailed),
    }
}
pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn candidate(id: &str) -> Option<Candidate> {
    if !valid_id(id) {
        return None;
    }
    let mut cache = CACHE.lock().ok()?;
    cache.retain(|(_, t)| t.elapsed() < Duration::from_secs(600));
    cache
        .iter()
        .find(|(c, _)| c.track.external_id == id)
        .map(|(c, _)| c.clone())
}
pub(super) fn quality(id: &str) -> u64 {
    candidate(id).map_or(0, |c| c.quality)
}
pub(super) fn probe_download(id: &str) -> Result<(), MusicError> {
    candidate(id).ok_or(MusicError::ProviderUnavailable)?;
    Config::read().map(|_| ())
}
pub(crate) fn configured() -> bool {
    Config::read().is_ok()
}

fn clean(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.chars().count() <= max && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}
fn duration(value: &Value) -> Option<u64> {
    value.as_u64().filter(|d| (1000..=1_200_000).contains(d))
}
fn isrc(value: &Value) -> Option<String> {
    let s = value.as_str()?.replace('-', "").to_ascii_uppercase();
    (s.len() == 12 && s.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(s)
}
fn cache_candidates(candidates: Vec<Candidate>) -> Vec<ExternalTrack> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(_, t)| t.elapsed() < Duration::from_secs(600));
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

pub(crate) fn deferred_duration(track: &ExternalTrack) -> bool {
    track.provider == MusicProvider::Flacora
        && track.duration_ms.is_none()
        && candidate(&track.external_id).is_some_and(|c| {
            c.track.duration_ms.is_none()
                && c.track.title == track.title
                && c.track.artists == track.artists
        })
}

fn build_candidate(
    item: &Value,
    evidence: &[Value],
    config: &Config,
    output: &Path,
) -> Option<Candidate> {
    build_metadata_candidate(item, evidence, config, output)
        .filter(|candidate| candidate.track.duration_ms.is_some())
}

// An incomplete recording is held locally for metadata corroboration only.
// It is never returned by search or passed to a downloader without a real duration.
fn build_metadata_candidate(
    item: &Value,
    evidence: &[Value],
    config: &Config,
    output: &Path,
) -> Option<Candidate> {
    if item["kind"] != "track" {
        return None;
    }
    let title = clean(&item["title"], 300)?;
    let original = track_url(item["url"].as_str()?)?;
    if evidence
        .iter()
        .any(|e| e["event"] == "recording" && e["ambiguous"] == true)
        || metadata::conflicting_isrc(item, evidence)
    {
        return None;
    }
    let record = evidence.iter().find(|e| e["event"] == "recording");
    let track = evidence.iter().find(|e| e["event"] == "track");
    let artist = track
        .and_then(|e| clean(&e["artist"], 128))
        .or_else(|| clean(&item["artist"], 128))
        .or_else(|| clean(&item["detail"], 128))?;
    if let Some(record_title) = track.and_then(|e| clean(&e["title"], 300)) {
        if !crate::matching::equivalent(&title, &record_title)
            || !crate::matching::versions_compatible(&title, &record_title)
        {
            return None;
        }
    }
    let duration_ms = record
        .and_then(|e| duration(&e["duration_ms"]))
        .or_else(|| duration(&item["duration_ms"]));
    let mut urls = vec![original.clone()];
    for event in evidence.iter().filter(|e| e["event"] == "links") {
        for value in event["links"].as_object()?.values() {
            if let Some(url) = value.as_str().and_then(track_url) {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
    }
    urls.truncate(8);
    let quality = urls
        .iter()
        .flat_map(|url| {
            config
                .downloaders
                .iter()
                .filter_map(|ext| ext.download_args(url, output).map(|p| p.0))
        })
        .max()?;
    let id: String = Sha256::digest(original.as_str().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Some(Candidate {
        track: ExternalTrack {
            provider: MusicProvider::Flacora,
            external_id: id,
            title,
            channel: None,
            artists: vec![artist],
            duration_ms,
        },
        urls,
        quality,
        isrc: record
            .and_then(|e| isrc(&e["isrc"]))
            .or_else(|| isrc(&item["isrc"])),
    })
}

fn qobuz_web_candidate(
    item: &Value,
    url: &Url,
    config: &Config,
    output: &Path,
) -> Option<Candidate> {
    if manifest::service_name(url) != Some("Qobuz") {
        return None;
    }
    let ext = config
        .downloaders
        .iter()
        .find(|ext| ext.id() == "qobuz-web")?;
    let (quality, _) = ext.download_args(url, output)?;
    let mut c = build_metadata_candidate(item, &[], config, output)?;
    c.track.duration_ms = None;
    c.quality = quality;
    Some(c)
}

fn search_with(
    config: &Config,
    query: &str,
    titles: &[String],
    current: &impl Fn() -> bool,
    lookup: impl Fn(&Url, Duration) -> Option<Vec<Value>>,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let started = Instant::now();
    let budget = || current() && started.elapsed() < SEARCH_LIMIT;
    let mut candidates = vec![];
    let mut unresolved_qobuz = vec![];
    let output = tempfile::tempdir().map_err(|_| MusicError::ProviderFailed)?;
    let mut answered = false;
    // Give catalogs with direct duration evidence a chance before slow
    // cross-service resolution. Final audio ordering is still by quality.
    let mut catalogs: Vec<_> = config.catalog.iter().collect();
    let deezer =
        Url::parse("https://www.deezer.com/track/1").map_err(|_| MusicError::ProviderFailed)?;
    catalogs.sort_by_key(|catalog| !catalog.accepts(&deezer));
    for catalog in catalogs.into_iter().take(3) {
        if !budget() {
            break;
        }
        let Ok(events) = process::run(
            catalog,
            &["--search".into(), query.into()],
            Duration::from_secs(20),
            budget,
        ) else {
            continue;
        };
        let Some(items) = events
            .iter()
            .find(|e| e["event"] == "catalog")
            .and_then(|e| e["page"]["items"].as_array())
        else {
            continue;
        };
        answered = true;
        crate::search_trace::event(
            "flacora_catalog_answered",
            || serde_json::json!({"items":items.len(),"tracks":items.iter().filter(|i|i["kind"]=="track").count()}),
        );
        for item in items
            .iter()
            .filter(|item| {
                item["kind"] == "track"
                    && (titles.is_empty()
                        || item["title"].as_str().is_some_and(|title| {
                            titles.iter().any(|expected| {
                                crate::matching::equivalent(expected, title)
                                    && crate::matching::versions_compatible(expected, title)
                            })
                        }))
            })
            .take(12)
        {
            if !budget() || candidates.len() >= 12 {
                break;
            }
            let Some(url) = item["url"].as_str().and_then(track_url) else {
                continue;
            };
            if !catalog.accepts(&url) {
                continue;
            }
            if manifest::service_name(&url) == Some("Qobuz") {
                crate::search_trace::event(
                    "flacora_qobuz_catalog_fields",
                    || serde_json::json!({"extension":catalog.id(),"fields":metadata::catalog_field_shapes(item)}),
                );
            }
            let direct = config.downloaders.iter().any(|ext| ext.accepts(&url));
            if let Some(c) = qobuz_web_candidate(item, &url, config, output.path()) {
                candidates.push(c);
                continue;
            }
            let mut evidence = vec![];
            if duration(&item["duration_ms"]).is_none() {
                if let Some(result) = lookup(&url, SEARCH_LIMIT.saturating_sub(started.elapsed())) {
                    evidence = result;
                    crate::search_trace::event(
                        "flacora_metadata_confirmed",
                        || serde_json::json!({"source":manifest::service_name(&url),"title":crate::search_trace::label(item["title"].as_str().unwrap_or_default(),300),"duration_ms":evidence.first().and_then(|e|duration(&e["duration_ms"]))}),
                    );
                }
            }
            if !direct || (duration(&item["duration_ms"]).is_none() && evidence.is_empty()) {
                for resolver in config.resolvers.iter().take(2) {
                    if !budget() {
                        break;
                    }
                    let Some(args) = resolver.resolve_args(&url) else {
                        continue;
                    };
                    if let Ok(result) =
                        process::run(resolver, &args, Duration::from_secs(12), budget)
                    {
                        metadata::merge_resolver_evidence(&mut evidence, result);
                        if evidence.iter().any(|e| {
                            e["event"] == "recording" && duration(&e["duration_ms"]).is_some()
                        }) && (direct || evidence.iter().any(|e| e["event"] == "links"))
                        {
                            break;
                        }
                    }
                }
            }
            if let Some(c) = build_candidate(item, &evidence, config, output.path()) {
                candidates.push(c);
            } else if let Some(c) = (manifest::service_name(&url) == Some("Qobuz")
                && unresolved_qobuz.len() < 12
                && item["duration_ms"].is_null()
                && evidence
                    .iter()
                    .filter(|e| e["event"] == "recording")
                    .all(|e| e["duration_ms"].is_null()))
            .then(|| build_metadata_candidate(item, &evidence, config, output.path()))
            .flatten()
            {
                if c.isrc.is_some() {
                    unresolved_qobuz.push(c);
                    crate::search_trace::event(
                        "flacora_metadata_pending",
                        || serde_json::json!({"service":"Qobuz","reason":"missing_duration","evidence":"isrc"}),
                    );
                } else {
                    crate::search_trace::event(
                        "flacora_candidate_rejected",
                        || serde_json::json!({"service":"Qobuz","reason":"missing_duration_unverified_isrc"}),
                    );
                }
            } else {
                let has_duration = duration(&item["duration_ms"]).is_some()
                    || evidence.iter().any(|e| {
                        e["event"] == "recording" && duration(&e["duration_ms"]).is_some()
                    });
                crate::search_trace::event(
                    "flacora_candidate_rejected",
                    || serde_json::json!({"title":crate::search_trace::label(item["title"].as_str().unwrap_or_default(),300),"service":manifest::service_name(&url),"reason":if has_duration {"identity_or_downloader_unavailable"}else{"missing_duration"}}),
                );
            }
        }
    }
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    if !answered {
        return Err(if started.elapsed() >= SEARCH_LIMIT {
            MusicError::ProviderTimeout
        } else {
            MusicError::ProviderUnavailable
        });
    }
    // Resolve only against the independently supplied catalog metadata already
    // observed in this search. Never substitute the requested track's duration.
    let mut restored = Vec::new();
    for mut pending in unresolved_qobuz {
        match metadata::corroborated_qobuz_duration(&pending, &candidates) {
            Ok(ms) => {
                pending.track.duration_ms = Some(ms);
                crate::search_trace::event(
                    "flacora_metadata_confirmed",
                    || serde_json::json!({"source":"Qobuz","duration_ms":ms,"evidence":"independent_catalog_isrc"}),
                );
                restored.push(pending);
            }
            Err(reason) => crate::search_trace::event(
                "flacora_candidate_rejected",
                || serde_json::json!({"service":"Qobuz","reason":reason}),
            ),
        }
    }
    candidates.extend(restored);
    candidates.sort_by_key(|c| std::cmp::Reverse(c.quality));
    candidates.dedup_by(|a, b| a.track.external_id == b.track.external_id);
    candidates.truncate(12);
    Ok(cache_candidates(candidates))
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
    search_with(&Config::read()?, query, titles, current, metadata::fetch)
}

pub(super) fn prepare(
    id: &str,
    hint: &str,
    directory: &Path,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let _guard = lock()?;
    if candidate(id).is_none() && !hint.trim().is_empty() {
        // Storage keeps no search cache; rediscover the catalog entry by an
        // "artist title" query before downloading the exact descriptor ID.
        let current = || progress(0);
        search_with(&Config::read()?, hint, &[], &current, metadata::fetch)?;
    }
    let c = candidate(id).ok_or(MusicError::ProviderUnavailable)?;
    let config = Config::read()?;
    prepare_with(&config, &c, directory, progress)
}

fn prepare_with(
    config: &Config,
    c: &Candidate,
    directory: &Path,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let mut choices = vec![];
    for url in &c.urls {
        for ext in &config.downloaders {
            if c.track.duration_ms.is_none()
                && (ext.id() != "qobuz-web" || manifest::service_name(url) != Some("Qobuz"))
            {
                continue;
            }
            if let Some((rank, _)) = ext.download_args(url, directory) {
                choices.push((rank, ext, url));
            }
        }
    }
    crate::search_trace::event("flacora_download_plan", || {
        serde_json::json!({
            "compatible_choices": choices.len(), "limit": 4,
        })
    });
    choices.sort_by_key(|(rank, _, _)| std::cmp::Reverse(*rank));
    for (_, ext, url) in choices.into_iter().take(4) {
        if !progress(0) {
            return Err(validation::failure("prepare", "progress_rejected"));
        }
        let temp = tempfile::Builder::new()
            .prefix("flacora-")
            .tempdir_in(directory)
            .map_err(|_| validation::failure("prepare", "temporary_directory_failed"))?;
        let Some((_, args)) = ext.download_args(url, temp.path()) else {
            crate::search_trace::event("flacora_download_attempt", || {
                serde_json::json!({
                    "extension": ext.id(), "service": manifest::service_name(url),
                    "result": "invalid_extension_arguments",
                })
            });
            continue;
        };
        let trace = |result: &str| {
            crate::search_trace::event("flacora_download_attempt", || {
                serde_json::json!({
                    "extension":ext.id(), "service":manifest::service_name(url),
                    "result":result
                })
            });
        };
        trace("started");
        let Ok(events) = process::run(ext, &args, Duration::from_secs(120), || progress(0)) else {
            trace("extension_failed");
            continue;
        };
        let Ok(path) = selected_file(temp.path(), &events) else {
            trace("invalid_saved_file");
            continue;
        };
        if verify(&path, c).is_err() {
            trace("file_verification_failed");
            continue;
        }
        trace("verified");
        if !progress(
            path.metadata()
                .map_err(|_| validation::failure("prepare", "file_metadata_failed"))?
                .len(),
        ) {
            return Err(validation::failure("prepare", "progress_rejected"));
        }
        return Ok(PreparedAudio {
            path,
            directory: temp,
            expected_duration_ms: c.track.duration_ms,
        });
    }
    Err(MusicError::ProviderUnavailable)
}
