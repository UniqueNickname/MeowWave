use std::{
    io::{Read, Seek, SeekFrom},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::{ExternalTrack, MusicError, MusicProvider, MusicSearchProvider};

const RESULT_LIMIT: usize = 10;
const RECORDING_VIDEO_LIMIT: usize = 30;
const OUTPUT_LIMIT: u64 = 2 * 1024 * 1024;
const STDERR_LIMIT: u64 = 64 * 1024;
const MAX_DURATION: f64 = 1200.0;

mod albums;
mod manual;
mod metadata;
mod metadata_cache;
pub(super) mod netease;
mod stderr;
pub(super) use manual::probe_youtube_duration;
#[cfg(test)]
use metadata::parse_results;
use stderr::report_stderr;
#[cfg(test)]
use stderr::stderr_category;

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

// Redirect to a bounded temporary file instead of waiting on a pipe. Kill and
// reap the child on timeout, excess output, or I/O failure.
fn run(
    command: &mut Command,
    timeout: Duration,
    within_budget: impl Fn() -> bool,
) -> Result<Vec<u8>, MusicError> {
    #[cfg(test)]
    if let Some(bytes) = crate::transport::fixture::extractor_output(command) {
        return within_budget()
            .then_some(bytes)
            .ok_or(MusicError::ProviderFailed);
    }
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
            crate::search_trace::event(
                "extractor_spawn_failed",
                || serde_json::json!({"io_error": format!("{:?}", error.kind())}),
            );
            if error.kind() == std::io::ErrorKind::NotFound {
                MusicError::YtDlpMissing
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
            crate::search_trace::event("extractor_stopped", || serde_json::json!({"error": error}));
            report_stderr(&mut stderr);
            return Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(status)) => {
                eprintln!("meowwave: yt-dlp exit code: {:?}", status.code());
                return Err(report_stderr(&mut stderr));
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

fn search_target(
    provider: MusicSearchProvider,
    query: &str,
    limit: usize,
) -> Result<String, MusicError> {
    match provider {
        MusicSearchProvider::HitmosFm
        | MusicSearchProvider::Bandcamp
        | MusicSearchProvider::Netease
        | MusicSearchProvider::Flacora
        | MusicSearchProvider::Monochrome
        | MusicSearchProvider::YoutubeMusicAlbum => Err(MusicError::ProviderUnavailable),
        MusicSearchProvider::Youtube => Ok(format!("ytsearch{limit}:{query}")),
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
    titles: &[String],
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    if provider == MusicSearchProvider::YoutubeMusicAlbum {
        return albums::search(query, current);
    }
    let limit = if provider == MusicSearchProvider::Youtube && !titles.is_empty() {
        RECORDING_VIDEO_LIMIT
    } else {
        RESULT_LIMIT
    };
    let target = search_target(provider, query, limit)?;
    let playlist_end = limit.to_string();
    let mut command = command();
    command.args([
        "--flat-playlist",
        "--skip-download",
        "--dump-single-json",
        "--playlist-end",
        &playlist_end,
        "--",
        &target,
    ]);
    let bytes = run(&mut command, Duration::from_secs(30), &current)?;
    let mut tracks = metadata::parse_results_with_limit(provider.source(), &bytes, limit)?;
    if matches!(
        provider,
        MusicSearchProvider::YoutubeMusic | MusicSearchProvider::Youtube
    ) {
        let music = provider == MusicSearchProvider::YoutubeMusic;
        let mut budget = if music { 3 } else { 2 };
        for id in metadata::incomplete_video_ids(&bytes, query, music, titles) {
            if !current() {
                return Err(MusicError::ProviderFailed);
            }
            if tracks.iter().any(|track| {
                track.external_id == id
                    && if music {
                        track.channel.is_some()
                    } else {
                        !track.artists.is_empty()
                    }
            }) {
                continue;
            }
            if let Some(track) = metadata_cache::get(&id) {
                metadata_cache::merge_metadata(&mut tracks, track);
                crate::search_trace::event(
                    "video_metadata_cache_hit",
                    || serde_json::json!({"external_id": id}),
                );
                continue;
            }
            if budget == 0 {
                continue;
            }
            budget -= 1;
            let mut lookup = self::command();
            lookup.args([
                "--no-playlist",
                "--skip-download",
                "--dump-single-json",
                "--",
                &format!("https://www.youtube.com/watch?v={id}"),
            ]);
            let bytes = match run(&mut lookup, Duration::from_secs(12), &current) {
                Ok(bytes) => bytes,
                Err(MusicError::ProviderAuthenticationRequired) => {
                    // Do not repeatedly hydrate anonymous video metadata after
                    // the provider requests authentication.
                    if tracks.is_empty() {
                        return Err(MusicError::ProviderAuthenticationRequired);
                    }
                    break;
                }
                Err(_) => continue,
            };
            if let Ok(rows) = metadata::parse_video(&bytes) {
                for track in rows.into_iter().filter(|track| track.external_id == id) {
                    metadata_cache::put(track.clone());
                    metadata_cache::merge_metadata(&mut tracks, track);
                }
            }
        }
        tracks.truncate(limit);
    }
    Ok(tracks)
}

fn audio_target(provider: MusicProvider, id: &str) -> Result<(String, &'static str), MusicError> {
    if !provider.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    Ok(match provider {
        MusicProvider::HitmosFm
        | MusicProvider::Bandcamp
        | MusicProvider::Netease
        | MusicProvider::Flacora
        | MusicProvider::Monochrome => {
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
pub(super) fn probe(
    provider: MusicProvider,
    id: &str,
    current: &impl Fn() -> bool,
) -> Result<(), MusicError> {
    let (target, format) = audio_target(provider, id)?;
    let mut command = command();
    command.args([
        "--no-playlist",
        "--simulate",
        "--check-formats",
        "--format",
        format,
        "--match-filters",
        "duration <= 1200 & !is_live",
        "--print",
        "%(id)s",
        "--",
        &target,
    ]);
    let bytes = run(&mut command, Duration::from_secs(18), current)?;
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
                .is_ok_and(|size| i64::try_from(size).is_ok() && progress(size))
        })
    })?;
    let path = downloaded_path(directory.path(), i64::MAX as u64).inspect_err(|_| {
        crate::search_trace::event("download_artifact_rejected", || {
            serde_json::json!({"provider": provider, "reason": "missing_or_invalid_supported_audio_file"})
        });
    })?;
    Ok(super::PreparedAudio {
        path,
        directory,
        expected_duration_ms: None,
    })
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
mod tests;
