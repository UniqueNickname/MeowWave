//! One explicitly opened, unprivileged provider window; no challenge automation.
use std::{
    fs,
    io::Read,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use tauri::{
    webview::{DownloadEvent, NewWindowResponse, PageLoadEvent, WebviewWindowBuilder},
    AppHandle, Manager, Url, WebviewUrl, WindowEvent,
};
use tokio::sync::{oneshot, Semaphore};
use uuid::Uuid;

use crate::{
    audio::AudioError,
    auth::AuthClient,
    downloads::local_file::FileImportRequest,
    library::{local_audio::local_file_queue, local_profile::ProfileScope},
};

const HOST: &str = "spotidownloader.com";
const PAGE: &str = "https://spotidownloader.com/en20";
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const WINDOW_TIMEOUT: Duration = Duration::from_secs(300);
static WINDOW: Semaphore = Semaphore::const_new(1);

fn https_host(url: &Url, host: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some(host)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

pub(in crate::downloads) fn canonical_track(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    let id = url.path().strip_prefix("/track/")?;
    (https_host(&url, "open.spotify.com")
        && id.len() == 22
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    .then(|| format!("https://open.spotify.com/track/{id}"))
}

fn provider_https(url: &Url) -> bool {
    url.host_str().is_some_and(|host| {
        (host == HOST
            || host
                .strip_suffix(HOST)
                .is_some_and(|prefix| prefix.ends_with('.')))
            && https_host(url, host)
    })
}

fn from_provider(url: &Url) -> bool {
    provider_https(url)
        || (url.scheme() == "blob"
            && Url::parse(url.path()).is_ok_and(|inner| provider_https(&inner)))
}

fn suggested_mp3(path: &Path) -> bool {
    path.extension().is_none_or(|ext| {
        ext.eq_ignore_ascii_case("mp3")
            || ext.eq_ignore_ascii_case("bin")
            || ext.eq_ignore_ascii_case("download")
    })
}

fn matching_capture(actual: Option<&Path>, staged: &Path) -> bool {
    actual.is_some_and(|actual| {
        actual == staged
            || match (actual.canonicalize(), staged.canonicalize()) {
                (Ok(actual), Ok(staged)) => actual == staged,
                _ => false,
            }
    })
}

fn safe_host(url: &Url) -> String {
    let host = url.host_str().map(str::to_owned).or_else(|| {
        (url.scheme() == "blob")
            .then(|| Url::parse(url.path()).ok())
            .flatten()
            .and_then(|inner| inner.host_str().map(str::to_owned))
    });
    host.as_deref()
        .filter(|host| host.len() <= 128)
        .unwrap_or("(guest)")
        .to_owned()
}

fn provider_page(url: &Url) -> bool {
    https_host(url, HOST) && matches!(url.path(), "/" | "/en20" | "/ru20") && url.query().is_none()
}

fn plain_metadata(path: &Path, directory: bool) -> std::io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_attributes() & 0x400 != 0
        || if directory {
            !meta.is_dir()
        } else {
            !meta.is_file()
        }
    {
        return Err(std::io::Error::other("invalid browser staging path"));
    }
    Ok(meta)
}

fn capture_root(scope: &ProfileScope) -> Option<PathBuf> {
    Some(
        scope
            .path
            .parent()?
            .join(format!("browser-audio-{}", scope.device)),
    )
}

fn ensure_root(scope: &ProfileScope) -> Result<PathBuf, AudioError> {
    let root = capture_root(scope).ok_or(AudioError::AudioLinkStorageUnavailable)?;
    match fs::create_dir(&root) {
        Ok(()) => (),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(_) => return Err(AudioError::AudioLinkStorageUnavailable),
    };
    plain_metadata(&root, true).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let present = fs::read_dir(&root)
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?
        .take(32)
        .count();
    if present >= 32 {
        return Err(AudioError::AudioLinkStorageUnavailable);
    }
    Ok(root)
}

pub(in crate::downloads) async fn enqueue(
    app: &AppHandle,
    auth: &AuthClient,
    scope: &ProfileScope,
    request: FileImportRequest,
    spotify_url: &str,
) -> Result<Option<String>, AudioError> {
    let Some(track) = canonical_track(spotify_url) else {
        return Err(AudioError::ExternalSourceMissing);
    };
    if !enabled(scope).await {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let _lane = WINDOW.try_acquire().map_err(|_| AudioError::DownloadBusy)?;
    local_file_queue::sweep_browser_captures(auth, scope, capture_root(scope).as_deref()).await?;
    let root = ensure_root(scope)?;
    let staging = tempfile::Builder::new()
        .prefix("session-")
        .tempdir_in(&root)
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let audio = staging.path().join("track.mp3");
    if !capture(app, auth, scope, &track, &audio).await? {
        return Ok(None);
    }
    let metadata = plain_metadata(&audio, false).map_err(|_| AudioError::AudioFormatUnsupported)?;
    if !(1..=MAX_BYTES).contains(&metadata.len()) {
        return Err(AudioError::AudioFormatUnsupported);
    }
    // Chromium may suggest a generic filename; only accept MP3 bytes.
    let mut header = [0; 16];
    let count = fs::File::open(&audio)
        .and_then(|mut file| file.read(&mut header))
        .map_err(|_| AudioError::AudioFormatUnsupported)?;
    if !super::local_file::signature("mp3", &header[..count]) {
        return Err(AudioError::AudioFormatUnsupported);
    }
    if !enabled(scope).await {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let id = local_file_queue::enqueue_browser_capture(auth, scope, request, &audio).await?;
    if id.1 {
        let _ = staging.keep();
    }
    Ok(Some(id.0))
}

async fn enabled(scope: &ProfileScope) -> bool {
    crate::music::provider_policy::load(scope)
        .await
        .download
        .spotidownloader()
        .is_some_and(|choice| choice.enabled)
}

type Completion = Arc<Mutex<Option<oneshot::Sender<Result<bool, AudioError>>>>>;

fn finish(sender: &Completion, result: Result<bool, AudioError>) {
    if let Ok(mut sender) = sender.lock() {
        if let Some(sender) = sender.take() {
            let _ = sender.send(result);
        }
    }
}

async fn capture(
    app: &AppHandle,
    auth: &AuthClient,
    scope: &ProfileScope,
    track: &str,
    audio: &Path,
) -> Result<bool, AudioError> {
    let address = Url::parse(PAGE).map_err(|_| AudioError::ExternalSourceMissing)?;
    // A validated 22-character Spotify ID is the only data inserted in this script.
    // Never click a provider control, submit the form, or access a CAPTCHA frame.
    let track = serde_json::to_string(track).map_err(|_| AudioError::ExternalSourceMissing)?;
    let prefill = format!(
        r#"(() => {{
      const input = document.querySelector('input[aria-label="Search Input"], input[type="url"], input[placeholder*="link" i]');
      if (!(input instanceof HTMLInputElement) || input.value || !input.getClientRects().length) return;
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(input, {track});
      input.dispatchEvent(new Event('input', {{ bubbles: true }}));
    }})();"#
    );
    let (sender, mut receiver) = oneshot::channel();
    let completion: Completion = Arc::new(Mutex::new(Some(sender)));
    let download_complete = completion.clone();
    let destination = audio.to_path_buf();
    let requested = Mutex::new(None::<Url>);
    let label = format!("spoti-audio-{}", Uuid::new_v4());
    let popup_app = app.clone();
    let popup_label = label.clone();
    let window = WebviewWindowBuilder::new(app, label, WebviewUrl::External(address))
        .title("MeowWave · SpotiDownloader")
        .inner_size(900.0, 720.0)
        .incognito(true)
        .on_navigation(|url| {
            let allowed = from_provider(url);
            if !allowed {
                eprintln!("meowwave: spoti navigation blocked host={}", safe_host(url));
            }
            allowed
        })
        .on_new_window(move |url, _| {
            // Keep ordinary first-party download links in the same captured window.
            // Ad popups, third-party hosts and schemes never become attached windows.
            if from_provider(&url) {
                let app = popup_app.clone();
                let label = popup_label.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(window) = app.get_webview_window(&label) {
                        eprintln!("meowwave: spoti first-party popup routed to download window");
                        let _ = window.navigate(url);
                    }
                });
            } else {
                eprintln!("meowwave: spoti popup blocked host={}", safe_host(&url));
            }
            NewWindowResponse::Deny
        })
        .on_page_load(move |window, payload| {
            if payload.event() == PageLoadEvent::Finished && provider_page(payload.url()) {
                let _ = window.eval(&prefill);
            }
        })
        .on_download(move |_, event| match event {
            DownloadEvent::Requested {
                url,
                destination: path,
            } => {
                let Ok(mut accepted) = requested.lock() else {
                    return false;
                };
                if accepted.is_some() {
                    return false;
                }
                if !from_provider(&url) {
                    eprintln!(
                        "meowwave: spoti download rejected origin host={}",
                        safe_host(&url)
                    );
                    finish(
                        &download_complete,
                        Err(AudioError::DownloadSpotiUntrustedOrigin),
                    );
                    return false;
                }
                if !suggested_mp3(path) {
                    eprintln!("meowwave: spoti download rejected suggested type");
                    finish(&download_complete, Err(AudioError::AudioFormatUnsupported));
                    return false;
                }
                *accepted = Some(url);
                *path = destination.clone();
                eprintln!("meowwave: spoti download started");
                true
            }
            DownloadEvent::Finished { url, path, success } => {
                let accepted = requested
                    .lock()
                    .ok()
                    .is_some_and(|entry| entry.as_ref() == Some(&url));
                if accepted {
                    let result = if success && matching_capture(path.as_deref(), &destination) {
                        eprintln!("meowwave: spoti download completed");
                        Ok(true)
                    } else {
                        eprintln!("meowwave: spoti download did not complete to staging");
                        Err(AudioError::DownloadSpotiNoFile)
                    };
                    finish(&download_complete, result);
                }
                true
            }
            _ => false,
        })
        .build()
        .map_err(|_| AudioError::ExternalProviderUnavailable)?;
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            finish(&completion, Ok(false));
        }
    });

    let wait = async {
        let mut poll = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                value = &mut receiver => return value.unwrap_or(Ok(false)),
                _ = poll.tick() => {
                    if crate::library::local_profile::profile_scope(auth).await.ok().as_ref() != Some(scope) {
                        return Err(AudioError::AudioProfileUnavailable);
                    }
                    if !enabled(scope).await {
                        return Err(AudioError::ExternalProviderUnavailable);
                    }
                    if fs::metadata(audio).is_ok_and(|meta| meta.len() > MAX_BYTES) {
                        return Err(AudioError::AudioFormatUnsupported);
                    }
                }
            }
        }
    };
    let result = tokio::time::timeout(WINDOW_TIMEOUT, wait)
        .await
        .unwrap_or_else(|_| {
            eprintln!("meowwave: spoti window timed out without a verified download");
            Err(AudioError::DownloadSpotiNoFile)
        });
    let _ = window.destroy();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_accepts_only_one_spotify_track() {
        let valid = "https://open.spotify.com/track/0123456789AbCdEfGhIjKl";
        assert_eq!(
            canonical_track(&format!("{valid}?si=unused")).as_deref(),
            Some(valid)
        );
        for value in [
            valid.replace("/track/", "/album/"),
            valid.replace("spotify.com", "spotify.com.example.org"),
            valid.replace("https:", "http:"),
            valid.replace("open.spotify.com", "a@open.spotify.com"),
        ] {
            assert!(canonical_track(&value).is_none());
        }
    }

    #[test]
    fn generic_name_is_allowed_but_cover_zip_and_executable_are_rejected() {
        for name in ["download", "song.MP3", "file.bin", "incomplete.download"] {
            assert!(suggested_mp3(Path::new(name)));
        }
        for name in [
            "cover.webp",
            "cover.jpg",
            "album.zip",
            "track.exe",
            "track.mp3.exe",
        ] {
            assert!(!suggested_mp3(Path::new(name)));
        }
        assert!(!matching_capture(
            Some(Path::new("elsewhere.mp3")),
            Path::new("track.mp3")
        ));
        assert!(matching_capture(
            Some(Path::new("track.mp3")),
            Path::new("track.mp3")
        ));
    }

    #[test]
    fn downloaded_bytes_must_come_from_the_provider_origin() {
        assert!(from_provider(
            &Url::parse("blob:https://spotidownloader.com/e").unwrap()
        ));
        assert!(from_provider(
            &Url::parse("https://spotidownloader.com/media.mp3").unwrap()
        ));
        assert!(from_provider(
            &Url::parse("https://cdn.spotidownloader.com/download?id=opaque").unwrap()
        ));
        assert!(from_provider(
            &Url::parse("blob:https://www.spotidownloader.com/e").unwrap()
        ));
        assert!(!provider_page(
            &Url::parse("https://spotidownloader.com/download/track").unwrap()
        ));
        for url in [
            "https://untrusted-spotidownloader.com/a.mp3",
            "https://spotidownloader.com.evil.example/a.mp3",
            "http://spotidownloader.com/a.mp3",
            "blob:https://open.spotify.com/a",
            "file:///C:/a.mp3",
            "https://spotidownloader.com:4433/a.mp3",
        ] {
            assert!(!from_provider(&Url::parse(url).unwrap()));
        }
    }
}
