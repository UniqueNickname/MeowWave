use std::{
    io::{Read, Seek, SeekFrom},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;

use super::{ExternalTrack, MusicError, MusicProvider, MusicSearchProvider};

const RESULT_LIMIT: usize = 10;
const OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;
const STDERR_LIMIT: u64 = 64 * 1024;
const MAX_DURATION: f64 = 1200.0;

#[derive(Deserialize)]
struct SearchResponse {
    entries: Vec<Option<Entry>>,
}

#[derive(Deserialize)]
struct Entry {
    id: Option<String>,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    duration: Option<f64>,
    live_status: Option<String>,
}

fn clean_label(value: Option<String>, max: usize) -> Option<String> {
    let value: String = value?
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect();
    (!value.trim().is_empty()).then_some(value)
}

fn parse_results(provider: MusicProvider, bytes: &[u8]) -> Result<Vec<ExternalTrack>, MusicError> {
    let response: SearchResponse = serde_json::from_slice(bytes).map_err(|error| {
        eprintln!(
            "meowwave: yt-dlp invalid search JSON: {:?}",
            error.classify()
        );
        MusicError::ProviderFailed
    })?;
    let mut seen = std::collections::HashSet::new();
    Ok(response
        .entries
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let id = entry.id?;
            let id = if provider == MusicProvider::Soundcloud {
                id.strip_prefix("soundcloud:tracks:")
                    .unwrap_or(&id)
                    .to_owned()
            } else {
                id
            };
            if !provider.valid_id(&id) {
                return None;
            }
            let title = clean_label(entry.title, 300)?;
            let seconds = entry.duration?;
            if !seconds.is_finite()
                || !(1.0..=MAX_DURATION).contains(&seconds)
                || matches!(
                    entry.live_status.as_deref(),
                    Some("is_live" | "is_upcoming")
                )
                || !seen.insert(id.clone())
            {
                return None;
            }
            Some(ExternalTrack {
                provider,
                external_id: id,
                title,
                channel: clean_label(entry.channel.or(entry.uploader), 128),
                duration_ms: Some((seconds * 1000.0).round() as u64),
            })
        })
        .take(RESULT_LIMIT)
        .collect())
}

fn command() -> Command {
    let mut command =
        Command::new(std::env::var_os("MEOWWAVE_YTDLP_PATH").unwrap_or_else(|| "yt-dlp".into()));
    command.args([
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-cache-dir",
        "--no-progress",
        "--no-warnings",
        "--socket-timeout",
        "10",
        "--retries",
        "1",
        "--fragment-retries",
        "1",
        "--xff",
        "never",
    ]);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command
}

// Report only fixed categories: raw extractor errors can contain signed URLs.
fn stderr_category(bytes: &[u8]) -> &'static str {
    let message = String::from_utf8_lossy(bytes).to_lowercase();
    if message.contains("sign in") || message.contains("login required") {
        "authentication required"
    } else if message.contains("requested format is not available") {
        "requested audio format unavailable"
    } else if message.contains("http error 429") {
        "HTTP 429 (rate limited)"
    } else if message.contains("http error 403") {
        "HTTP 403 (access forbidden)"
    } else if message.contains("http error 404") {
        "HTTP 404 (not found)"
    } else if message.contains("timed out") {
        "network timeout"
    } else if message.contains("certificate") {
        "TLS certificate error"
    } else if message.contains("unsupported url") {
        "unsupported extractor URL"
    } else if message.contains("unable to download") {
        "provider request failed"
    } else if message.contains("no such option") || message.contains("unrecognized arguments") {
        "unsupported yt-dlp argument"
    } else {
        "extractor failed (unclassified)"
    }
}

fn report_stderr(stderr: &mut std::fs::File) {
    let mut bytes = Vec::new();
    if stderr.seek(SeekFrom::Start(0)).is_ok()
        && stderr.take(STDERR_LIMIT).read_to_end(&mut bytes).is_ok()
    {
        eprintln!("meowwave: yt-dlp: {}", stderr_category(&bytes));
    }
}

// Redirect to a bounded temporary file instead of waiting on a pipe. Kill and
// reap the child on timeout, excess output, or I/O failure.
fn run(
    command: &mut Command,
    timeout: Duration,
    within_budget: impl Fn() -> bool,
) -> Result<Vec<u8>, MusicError> {
    let mut output = tempfile::tempfile().map_err(|_| MusicError::ProviderFailed)?;
    let writer = output.try_clone().map_err(|_| MusicError::ProviderFailed)?;
    let mut stderr = tempfile::tempfile().map_err(|_| MusicError::ProviderFailed)?;
    let stderr_writer = stderr.try_clone().map_err(|_| MusicError::ProviderFailed)?;
    let mut child = command
        .stdout(Stdio::from(writer))
        .stderr(Stdio::from(stderr_writer))
        .spawn()
        .map_err(|error| {
            eprintln!("meowwave: yt-dlp spawn failed: {:?}", error.kind());
            if error.kind() == std::io::ErrorKind::NotFound {
                MusicError::ProviderUnavailable
            } else {
                MusicError::ProviderFailed
            }
        })?;
    let started = Instant::now();
    loop {
        let over_limit = output
            .metadata()
            .map_or(true, |metadata| metadata.len() > OUTPUT_LIMIT)
            || stderr
                .metadata()
                .map_or(true, |metadata| metadata.len() > STDERR_LIMIT)
            || !within_budget();
        let failure = if over_limit {
            Some(MusicError::ProviderFailed)
        } else if started.elapsed() >= timeout {
            Some(MusicError::ProviderTimeout)
        } else {
            None
        };
        if let Some(error) = failure {
            let _ = child.kill();
            let _ = child.wait();
            eprintln!("meowwave: yt-dlp stopped: {error:?}");
            report_stderr(&mut stderr);
            return Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => {
                eprintln!("meowwave: yt-dlp exit code: {:?}", status.code());
                report_stderr(&mut stderr);
                return Err(MusicError::ProviderFailed);
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(MusicError::ProviderFailed);
            }
        }
    }
    if !within_budget() {
        return Err(MusicError::ProviderFailed);
    }
    output
        .seek(SeekFrom::Start(0))
        .map_err(|_| MusicError::ProviderFailed)?;
    let mut bytes = Vec::new();
    output
        .take(OUTPUT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| MusicError::ProviderFailed)?;
    if bytes.len() as u64 > OUTPUT_LIMIT {
        return Err(MusicError::ProviderFailed);
    }
    Ok(bytes)
}

fn search_target(provider: MusicSearchProvider, query: &str) -> Result<String, MusicError> {
    match provider {
        MusicSearchProvider::Hitmoz | MusicSearchProvider::HitmosFm => {
            Err(MusicError::ProviderUnavailable)
        }
        MusicSearchProvider::Youtube => Ok(format!("ytsearch{RESULT_LIMIT}:{query}")),
        MusicSearchProvider::Soundcloud => Ok(format!("scsearch{RESULT_LIMIT}:{query}")),
        MusicSearchProvider::YoutubeMusic => {
            let mut url = reqwest::Url::parse("https://music.youtube.com/search")
                .map_err(|_| MusicError::ProviderFailed)?;
            url.query_pairs_mut().append_pair("q", query);
            url.set_fragment(Some("songs"));
            Ok(url.to_string())
        }
    }
}

pub(super) fn search(
    provider: MusicSearchProvider,
    query: &str,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let target = search_target(provider, query)?;
    let mut command = command();
    command.args([
        "--flat-playlist",
        "--skip-download",
        "--dump-single-json",
        "--playlist-end",
        "10",
        "--",
        &target,
    ]);
    let bytes = run(&mut command, Duration::from_secs(30), || true)?;
    parse_results(provider.source(), &bytes)
}

fn audio_target(provider: MusicProvider, id: &str) -> Result<(String, &'static str), MusicError> {
    if !provider.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    Ok(match provider {
        MusicProvider::Hitmoz | MusicProvider::HitmosFm => {
            return Err(MusicError::ProviderUnavailable);
        }
        MusicProvider::Youtube => (
            format!("https://www.youtube.com/watch?v={id}"),
            "bestaudio[ext=m4a][protocol=https]",
        ),
        MusicProvider::Soundcloud => (
            format!("https://api.soundcloud.com/tracks/{id}"),
            concat!(
                "bestaudio[ext=m4a][url^=https][format_id!*=preview]",
                "/bestaudio[ext=mp3][url^=https][format_id!*=preview]"
            ),
        ),
    })
}

// A flat search result only proves that a listing exists. Check the same
// selected format used by prepare, including actual format accessibility.
pub(super) fn probe(provider: MusicProvider, id: &str) -> Result<(), MusicError> {
    let (target, format) = audio_target(provider, id)?;
    let mut command = command();
    command.args([
        "--no-playlist",
        "--simulate",
        "--check-formats",
        "--format",
        format,
        "--max-filesize",
        "40M",
        "--match-filters",
        "duration <= 1200 & !is_live",
        "--print",
        "%(id)s",
        "--",
        &target,
    ]);
    let bytes = run(&mut command, Duration::from_secs(18), || true)?;
    let actual = std::str::from_utf8(&bytes)
        .map_err(|_| MusicError::ProviderFailed)?
        .trim();
    if actual == id
        || (provider == MusicProvider::Soundcloud
            && actual.strip_prefix("soundcloud:tracks:") == Some(id))
    {
        Ok(())
    } else {
        Err(MusicError::ProviderFailed)
    }
}

pub(super) fn prepare(
    provider: MusicProvider,
    id: &str,
    root: Option<&std::path::Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<super::PreparedAudio, MusicError> {
    const FILE_LIMIT: u64 = 40 * 1024 * 1024;
    if !provider.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    let mut builder = tempfile::Builder::new();
    builder.prefix("meowwave-audio-");
    let directory = match root {
        Some(root) => builder.tempdir_in(root),
        None => builder.tempdir(),
    }
    .map_err(|_| MusicError::ProviderFailed)?;
    let mut command = command();
    let (target, format) = audio_target(provider, id)?;
    command.args([
        "--no-playlist",
        "--abort-on-unavailable-fragments",
        "--format",
        format,
        "--max-filesize",
        "40M",
        "--match-filters",
        "duration <= 1200 & !is_live",
        "--no-overwrites",
        "--output",
    ]);
    command.arg(directory.path().join("audio.%(ext)s"));
    command.args(["--", &target]);
    run(&mut command, Duration::from_secs(120), || {
        std::fs::read_dir(directory.path()).is_ok_and(|entries| {
            entries
                .map(|entry| entry.and_then(|entry| entry.metadata()).map(|m| m.len()))
                .try_fold(0_u64, |sum, size| size.map(|size| sum.saturating_add(size)))
                .is_ok_and(|size| size <= FILE_LIMIT && progress(size))
        })
    })?;
    let path = downloaded_path(directory.path(), FILE_LIMIT)?;
    Ok(super::PreparedAudio { path, directory })
}

fn downloaded_path(
    directory: &std::path::Path,
    limit: u64,
) -> Result<std::path::PathBuf, MusicError> {
    let mut found = None;
    for extension in ["m4a", "mp3"] {
        let path = directory.join(format!("audio.{extension}"));
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) => {
                if found.is_some() || !metadata.is_file() || !(1..=limit).contains(&metadata.len())
                {
                    return Err(MusicError::ProviderFailed);
                }
                found = Some(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(MusicError::ProviderFailed),
        }
    }
    found.ok_or(MusicError::ProviderFailed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_stderr_without_disclosing_urls() {
        assert_eq!(
            stderr_category(b"ERROR: HTTP Error 403: https://example.test/?token=secret"),
            "HTTP 403 (access forbidden)"
        );
        assert_eq!(
            stderr_category(b"Sign in to confirm"),
            "authentication required"
        );
        assert_eq!(
            stderr_category(b"secret"),
            "extractor failed (unclassified)"
        );
    }

    #[test]
    fn accepts_one_complete_supported_audio_file_only() {
        let directory = tempfile::tempdir().unwrap();
        let mp3 = directory.path().join("audio.mp3");
        std::fs::write(&mp3, b"fixture").unwrap();
        assert_eq!(downloaded_path(directory.path(), 8).unwrap(), mp3);
        assert!(downloaded_path(directory.path(), 3).is_err());
        let m4a = directory.path().join("audio.m4a");
        std::fs::write(&m4a, b"fixture").unwrap();
        assert!(downloaded_path(directory.path(), 8).is_err());
        std::fs::remove_file(mp3).unwrap();
        assert_eq!(downloaded_path(directory.path(), 8).unwrap(), m4a);
    }

    #[test]
    fn music_search_is_song_filtered_and_query_cannot_change_the_url() {
        let query = "песня & #songs?x=1";
        let target = search_target(MusicSearchProvider::YoutubeMusic, query).unwrap();
        let url = reqwest::Url::parse(&target).unwrap();
        assert_eq!(url.host_str(), Some("music.youtube.com"));
        assert_eq!(url.path(), "/search");
        assert_eq!(url.fragment(), Some("songs"));
        assert_eq!(url.query_pairs().count(), 1);
        assert_eq!(url.query_pairs().next().unwrap().1, query);
        assert_eq!(
            search_target(MusicSearchProvider::Youtube, query).unwrap(),
            format!("ytsearch10:{query}")
        );
    }

    #[test]
    fn search_results_are_bounded_and_keep_provider_ids() {
        let bytes = br#"{"entries":[
            null,
            {"id":"abcdefghijk","title":"A track","channel":"Artist","duration":180.5},
            {"id":"abcdefghijk","title":"Duplicate","duration":180},
            {"id":"bad/../../x","title":"Invalid","duration":180},
            {"id":"ABCDEFGHIJK","title":"Live","duration":30,"live_status":"is_live"},
            {"id":"0123456789A","title":"Too long","duration":1201},
            {"id":"0123456789B","title":"Other","uploader":"Uploader","duration":60}
        ]}"#;
        let results = parse_results(MusicProvider::Youtube, bytes).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].external_id, "abcdefghijk");
        assert_eq!(results[0].duration_ms, Some(180_500));
        assert_eq!(results[1].channel.as_deref(), Some("Uploader"));
        assert!(!MusicProvider::Youtube.valid_id("--help"));
        assert!(!MusicProvider::Youtube.valid_id("https://x.y"));
    }

    #[test]
    fn soundcloud_search_preserves_numeric_track_identity() {
        let target = search_target(MusicSearchProvider::Soundcloud, "Artist Song").unwrap();
        assert_eq!(target, "scsearch10:Artist Song");
        let bytes = br#"{"entries":[
            {"id":"12345678901","title":"Song","uploader":"Artist","duration":180.5},
            {"id":"soundcloud:tracks:12345678901","title":"Duplicate","duration":180},
            {"id":"0123","title":"Invalid","duration":180},
            {"id":"https://example.test","title":"Invalid","duration":180}
        ]}"#;
        let tracks = parse_results(MusicProvider::Soundcloud, bytes).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].provider, MusicProvider::Soundcloud);
        assert_eq!(tracks[0].external_id, "12345678901");
        assert_eq!(tracks[0].duration_ms, Some(180_500));
        assert!(!MusicProvider::Soundcloud.valid_id("12a"));
    }

    #[test]
    fn malformed_provider_response_is_not_an_empty_success() {
        assert!(matches!(
            parse_results(MusicProvider::Youtube, b"not json"),
            Err(MusicError::ProviderFailed)
        ));
    }
}
