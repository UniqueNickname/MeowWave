//! Transfer only a full MP3 or FLAC associated with the selected public track page.
use super::{
    album_page,
    catalog::{parse_album, parse_offers, Format, Offer},
    media_url, network_error, BrowserlessCatalog, SongPage,
};
use crate::{MusicError, PreparedAudio};
use reqwest::{header, Response, StatusCode, Url};
use std::{
    future::Future,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const LIMIT: u64 = 128 * 1024 * 1024;

fn run<T>(work: impl Future<Output = Result<T, MusicError>>) -> Result<T, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderUnavailable)?
        .block_on(work)
}

async fn cancelable<T>(
    current: &impl Fn() -> bool,
    work: impl Future<Output = Result<T, MusicError>>,
) -> Result<T, MusicError> {
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    tokio::select! {
        biased;
        _ = async {
            while current() { tokio::time::sleep(Duration::from_millis(75)).await; }
        } => Err(MusicError::ProviderFailed),
        result = work => result,
    }
}

async fn offers(client: &BrowserlessCatalog, song: &SongPage) -> Result<Vec<Offer>, MusicError> {
    let page = client.get_page(song.url()).await?;
    let offers = parse_offers(&page, song).map_err(|_| MusicError::ProviderFailed)?;
    if offers.is_empty() {
        return Err(MusicError::ProviderUnavailable);
    }
    Ok(offers)
}

async fn duration(client: &BrowserlessCatalog, song: &SongPage) -> Result<u64, MusicError> {
    let url = album_page(song.album()).ok_or(MusicError::InvalidQuery)?;
    let html = client.get_page(url.clone()).await?;
    let album = parse_album(&html, &url).map_err(|_| MusicError::ProviderFailed)?;
    album
        .tracks
        .into_iter()
        .find(|track| track.page == *song)
        .and_then(|track| track.duration_ms)
        .map(u64::from)
        .ok_or(MusicError::ProviderUnavailable)
}

/// Verify a track's album identity and availability without transferring its audio.
pub fn inspect_track(song: &SongPage) -> Result<u64, MusicError> {
    run(async {
        let client = BrowserlessCatalog::new("MeowWave/0.1")?;
        let expected = duration(&client, song).await?;
        offers(&client, song).await?;
        Ok(expected)
    })
}

fn extension(format: Format) -> &'static str {
    match format {
        Format::Mp3 => "mp3",
        Format::Flac => "flac",
    }
}

async fn response(client: &BrowserlessCatalog, offer: &Offer) -> Result<Response, MusicError> {
    let mut url: Url = offer.url.clone();
    for redirects in 0..=2 {
        if !media_url(&url)
            || !url
                .path()
                .to_ascii_lowercase()
                .ends_with(extension(offer.format))
        {
            return Err(MusicError::ProviderUnavailable);
        }
        let response = client
            .client
            .get(url.clone())
            .timeout(Duration::from_secs(45))
            .send()
            .await
            .map_err(network_error)?;
        if response.status().is_redirection() && redirects < 2 {
            let target = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|value| url.join(value).ok())
                .ok_or(MusicError::ProviderUnavailable)?;
            // Accept only redirects retaining the checked file identity.
            if target.path().rsplit('/').next() != url.path().rsplit('/').next() {
                return Err(MusicError::ProviderUnavailable);
            }
            url = target;
            continue;
        }
        return match response.status() {
            StatusCode::OK => Ok(response),
            StatusCode::FORBIDDEN
            | StatusCode::UNAUTHORIZED
            | StatusCode::NOT_FOUND
            | StatusCode::GONE => Err(MusicError::ProviderUnavailable),
            StatusCode::TOO_MANY_REQUESTS => Err(MusicError::DiscoveryBusy),
            _ => Err(MusicError::ProviderFailed),
        };
    }
    Err(MusicError::ProviderUnavailable)
}

fn signature(bytes: &[u8], format: Format) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    match format {
        Format::Flac => bytes.starts_with(b"fLaC"),
        Format::Mp3 => bytes.starts_with(b"ID3") || (bytes[0] == 0xff && bytes[1] & 0xe0 == 0xe0),
    }
}

async fn download(
    client: &BrowserlessCatalog,
    offer: &Offer,
    root: Option<&Path>,
    expected: u64,
    progress: &impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let mut response = response(client, offer).await?;
    let content_len = response.content_length();
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| value.split(';').next());
    if content_len.is_some_and(|len| len == 0 || len > LIMIT)
        || mime
            .is_some_and(|mime| !mime.starts_with("audio/") && mime != "application/octet-stream")
    {
        return Err(MusicError::ProviderFailed);
    }
    let dir = root
        .map_or_else(tempfile::tempdir, tempfile::tempdir_in)
        .map_err(|_| MusicError::ProviderFailed)?;
    let path = dir
        .path()
        .join(format!("audio.{}", extension(offer.format)));
    let mut out = std::fs::File::create(&path).map_err(|_| MusicError::ProviderFailed)?;
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        size += chunk.len() as u64;
        if size > LIMIT || !progress(size) {
            return Err(MusicError::ProviderFailed);
        }
        out.write_all(&chunk)
            .map_err(|_| MusicError::ProviderFailed)?;
    }
    if size < 4 || content_len.is_some_and(|len| len != size) {
        return Err(MusicError::ProviderFailed);
    }
    out.flush().map_err(|_| MusicError::ProviderFailed)?;
    let mut bytes = [0; 4];
    std::fs::File::open(&path)
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|_| MusicError::ProviderFailed)?;
    if !signature(&bytes, offer.format) {
        return Err(MusicError::ProviderFailed);
    }
    // Client/Storage still decode the container and verify expected duration before publishing.
    Ok(PreparedAudio {
        path,
        directory: dir,
        expected_duration_ms: Some(expected),
    })
}

/// Stage an exact track in a temporary directory before the caller's shared
/// decode/duration check. No mid-download retries, cookies, or alternate origins.
pub fn prepare_track(
    song: &SongPage,
    root: Option<&Path>,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    run(async {
        let client = BrowserlessCatalog::new("MeowWave/0.1")?;
        let current = || progress(0);
        let expected = cancelable(&current, duration(&client, song)).await?;
        let candidates = cancelable(&current, offers(&client, song)).await?;
        let mut error = MusicError::ProviderUnavailable;
        for offer in candidates.iter().take(3) {
            match cancelable(
                &current,
                download(&client, offer, root, expected, &progress),
            )
            .await
            {
                Ok(file) => return Ok(file),
                Err(MusicError::DiscoveryBusy) => return Err(MusicError::DiscoveryBusy),
                Err(problem) => error = problem,
            }
        }
        Err(error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_codec_must_match_binary_signature() {
        assert!(signature(b"fLaC", Format::Flac));
        assert!(signature(b"ID3\x03", Format::Mp3));
        assert!(!signature(b"ID3\x03", Format::Flac));
        assert!(!signature(b"<html>", Format::Mp3));
        assert!(!signature(b"<html>", Format::Flac));
    }
}
