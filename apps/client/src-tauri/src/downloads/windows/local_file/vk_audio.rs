//! Caller-directed Crawlora resolution; no VK session or catalog provider.
use std::time::Duration;

use meowwave_native_music::audio_provenance::{AudioOrigin, AudioProvenance, Delivery};
use meowwave_native_music::provider_registry::{
    diagnostics::observe_vk_response, vk_media_host, DomainRole, VK_MANUAL_API_HOST,
};
use reqwest::{header::HeaderValue, redirect::Policy, Client, Response};
use serde::Deserialize;
use url::Url;

use super::*;

const API_PATH: &str = "/api/v1/vk/music/tracks";
const API_LIMIT: usize = 512 * 1024;

#[derive(Deserialize)]
struct Reply {
    code: u16,
    #[serde(default)]
    data: serde_json::Value,
}

#[derive(Deserialize)]
struct Track {
    owner_id: i64,
    id: i64,
    #[serde(default)]
    content_restricted: serde_json::Value,
    #[serde(default)]
    audio_streams: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    #[serde(rename = "type")]
    kind: String,
    url: Option<String>,
    fallback_url: Option<String>,
}

fn media_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    let trusted = url.host_str().is_some_and(vk_media_host);
    (url.scheme() == "https"
        && trusted
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn api_error(code: u16) -> AudioError {
    match code {
        401 | 403 => AudioError::CrawloraAuthFailed,
        402 | 429 => AudioError::CrawloraRateLimited,
        400 => AudioError::VkLinkRejected,
        404 => AudioError::VkTrackMissing,
        _ => AudioError::CrawloraUnavailable,
    }
}

fn candidates(id: &str, body: &[u8]) -> Result<Vec<(&'static str, Url)>, AudioError> {
    let reply: Reply = serde_json::from_slice(body).map_err(|_| {
        eprintln!("meowwave: Crawlora response is not a valid envelope");
        AudioError::CrawloraUnavailable
    })?;
    if reply.code != 200 {
        eprintln!("meowwave: Crawlora response code {}", reply.code);
        return Err(api_error(reply.code));
    }
    let tracks: Vec<Track> = serde_json::from_value(reply.data).map_err(|_| {
        eprintln!("meowwave: Crawlora success response has invalid track data");
        AudioError::CrawloraUnavailable
    })?;
    let identity = crate::downloads::local_file::vk_audio_identity(id)
        .ok_or(AudioError::ExternalSourceMissing)?;
    let mut exact = tracks
        .into_iter()
        .filter(|track| (track.owner_id, track.id) == identity);
    let track = exact.next().ok_or(AudioError::VkTrackMissing)?;
    if exact.next().is_some() {
        return Err(AudioError::CrawloraUnavailable);
    }
    if !matches!(
        track.content_restricted,
        serde_json::Value::Null | serde_json::Value::Bool(false)
    ) {
        return Err(AudioError::VkTrackRestricted);
    }
    let mut urls = Vec::new();
    for (kind, extension) in [("flac", "flac"), ("aac", "m4a"), ("mp3", "mp3")] {
        for stream in track
            .audio_streams
            .iter()
            .filter(|stream| stream.kind == kind)
        {
            for value in [stream.url.as_deref(), stream.fallback_url.as_deref()]
                .into_iter()
                .flatten()
            {
                if let Some(url) = media_url(value) {
                    if !urls.iter().any(|(_, existing)| existing == &url) {
                        urls.push((extension, url));
                    }
                }
                if urls.len() == 6 {
                    return Ok(urls);
                }
            }
        }
    }
    if urls.is_empty() {
        eprintln!("meowwave: Crawlora returned no supported direct audio candidates");
        return Err(AudioError::ExternalAudioUnavailable);
    }
    eprintln!(
        "meowwave: Crawlora resolved {} direct audio candidates",
        urls.len()
    );
    Ok(urls)
}

pub(super) fn api_key() -> Result<HeaderValue, AudioError> {
    match std::env::var("MEOWWAVE_CRAWLORA_API_KEY") {
        Ok(value) => key_header(&zeroize::Zeroizing::new(value)),
        Err(std::env::VarError::NotPresent) => {
            key_header(include_str!(concat!(env!("OUT_DIR"), "/crawlora.key")))
        }
        Err(_) => Err(AudioError::CrawloraAuthFailed),
    }
}

fn key_header(secret: &str) -> Result<HeaderValue, AudioError> {
    if secret.is_empty() {
        return Err(AudioError::CrawloraKeyRequired);
    }
    if secret.len() > 4096 || !secret.bytes().all(|byte| (33..=126).contains(&byte)) {
        return Err(AudioError::CrawloraAuthFailed);
    }
    let mut header =
        HeaderValue::from_bytes(secret.as_bytes()).map_err(|_| AudioError::CrawloraAuthFailed)?;
    header.set_sensitive(true);
    Ok(header)
}

async fn resolve(job: &Job, id: &str) -> Result<Vec<(&'static str, Url)>, AudioError> {
    if !crate::downloads::local_file::valid_vk_audio_id(id) {
        return Err(AudioError::ExternalSourceMissing);
    }
    let header = api_key()?;
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| AudioError::CrawloraUnavailable)?;
    let mut url = Url::parse(&format!("https://{VK_MANUAL_API_HOST}{API_PATH}"))
        .map_err(|_| AudioError::CrawloraUnavailable)?;
    url.query_pairs_mut().append_pair("audios", id);
    let mut response = client
        .get(url)
        .header("x-api-key", header)
        .send()
        .await
        .map_err(|error| {
            eprintln!(
                "meowwave: Crawlora request failed (connect={}, timeout={})",
                error.is_connect(),
                error.is_timeout()
            );
            AudioError::CrawloraUnavailable
        })?;
    if let Some(host) = response.url().host_str() {
        observe_vk_response(host, DomainRole::ManualApi);
    }
    let status = response.status().as_u16();
    eprintln!("meowwave: Crawlora HTTP {status}");
    if status != 200 {
        return Err(api_error(status));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| {
        eprintln!("meowwave: Crawlora response body could not be read");
        AudioError::CrawloraUnavailable
    })? {
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        if chunk.len() > API_LIMIT.saturating_sub(bytes.len()) {
            eprintln!("meowwave: Crawlora response exceeded size limit");
            return Err(AudioError::CrawloraUnavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    candidates(id, &bytes)
}

fn media_client() -> Result<Client, AudioError> {
    Client::builder()
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 || media_url(attempt.url().as_str()).is_none() {
                attempt.error("unapproved media redirect")
            } else {
                attempt.follow()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| AudioError::ExternalAudioUnavailable)
}

async fn transfer(
    client: &Client,
    url: Url,
    audio: &Path,
    extension: &str,
    job: &Job,
) -> Result<(), AudioError> {
    let response = client.get(url).send().await.map_err(|error| {
        eprintln!(
            "meowwave: VK {extension} request failed (connect={}, timeout={}, redirect={})",
            error.is_connect(),
            error.is_timeout(),
            error.is_redirect()
        );
        AudioError::ExternalAudioUnavailable
    })?;
    if let Some(host) = response.url().host_str() {
        observe_vk_response(host, DomainRole::Media);
    }
    let status = response.status().as_u16();
    eprintln!("meowwave: VK {extension} HTTP {status}");
    if status != 200 {
        return Err(AudioError::ExternalAudioUnavailable);
    }
    write_audio(response, audio, extension, job).await
}

async fn write_audio(
    mut response: Response,
    audio: &Path,
    extension: &str,
    job: &Job,
) -> Result<(), AudioError> {
    let size = response.content_length();
    if size.is_some_and(|value| value == 0 || value > job.byte_budget) {
        return Err(AudioError::AudioLinkStorageUnavailable);
    }
    let mut output = File::create(audio).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let mut total = 0_u64;
    let mut header = Vec::with_capacity(12);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?
    {
        total = total
            .checked_add(chunk.len() as u64)
            .ok_or(AudioError::AudioFormatUnsupported)?;
        if total > job.byte_budget {
            return Err(AudioError::AudioLinkStorageUnavailable);
        }
        if !job.transfer_progress(total) {
            return Err(AudioError::DownloadCanceled);
        }
        let needed = (12_usize.saturating_sub(header.len())).min(chunk.len());
        header.extend_from_slice(&chunk[..needed]);
        if header.len() == 12 && !signature(extension, &header) {
            return Err(AudioError::AudioFormatUnsupported);
        }
        output
            .write_all(&chunk)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    }
    if size.is_some_and(|value| value != total) || !signature(extension, &header) {
        return Err(AudioError::AudioFormatUnsupported);
    }
    output
        .sync_all()
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    Ok(())
}

pub(super) async fn run(
    auth: &AuthClient,
    job: &Arc<Job>,
    target: &FileRecording,
    directory: &Path,
    id: &str,
) -> Result<(), AudioError> {
    {
        let mut profile = LocalAudioProfile::open(auth, Some(&job.scope.path)).await?;
        if profile.device != job.scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        if let Some((asset, _)) = profile.verified_managed(target.id).await? {
            if !job.progress(asset.size_bytes as u64) {
                return Err(AudioError::DownloadCanceled);
            }
            job.advance(Phase::Committing)?;
            return Ok(());
        }
    }
    let expected =
        expected_duration(target.duration_ms, None).ok_or(AudioError::DownloadIdentityMismatch)?;
    use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
    if !crate::music::central_policy::allows(auth, SourceOperation::Download, SourceId::VkMusic)
        .await
    {
        return Err(AudioError::ExternalProviderUnavailable);
    }
    let urls = resolve(job, id).await?;
    let client = media_client()?;
    let mut last = AudioError::ExternalAudioUnavailable;
    for (extension, url) in urls {
        // Recheck the selected profile before each bounded transfer.
        drop(
            crate::library::local_profile::hold_profile_scope(auth, &job.scope)
                .await
                .map_err(|_| AudioError::AudioProfileUnavailable)?,
        );
        job.attempt(
            Phase::Downloading,
            Some(DownloadAttempt::Provider {
                provider: meowwave_native_music::provider_registry::ProviderId::VkMusic,
            }),
        )?;
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        let staging =
            tempfile::tempdir_in(directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let audio = staging.path().join(format!("audio.{extension}"));
        let result = async {
            transfer(&client, url, &audio, extension, job).await?;
            let origin = crate::downloads::local_file::vk_audio_identity(id)
                .and_then(|(owner, track)| AudioOrigin::manual_vk(owner, track));
            verify_and_commit(
                auth,
                job,
                target,
                &audio,
                expected,
                CommitOrigin::new(AudioProvenance::new(Delivery::Manual, origin)),
            )
            .await
        }
        .await;
        match result {
            Ok(()) => return Ok(()),
            Err(
                error @ (AudioError::ExternalAudioUnavailable
                | AudioError::AudioFormatUnsupported
                | AudioError::DownloadIdentityMismatch),
            ) => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_id_and_quality_order_without_rewriting_stream_urls() {
        let response = br#"{"code":200,"data":[{"owner_id":-123,"id":456,"duration":254,"stream_duration":30,
          "audio_streams":[{"type":"mp3","url":"https://ok1.vkuser.net/?sig=mp3"},
          {"type":"aac","url":"https://ok1.vkuser.net/?sig=aac"},
          {"type":"flac","url":"https://ok1.vkuser.net/?sig=flac","fallback_url":"https://vd1.okcdn.ru/?sig=flac"},
          {"type":"hls_ts","url":"https://ok1.vkuser.net/track.m3u8"}]}]}"#;
        let urls = candidates("-123_456", response).unwrap();
        assert_eq!(
            candidates("-123_456_ab0123456789cd3456", response).unwrap(),
            urls
        );
        assert_eq!(
            candidates("-124_456_ab0123456789cd3456", response),
            Err(AudioError::VkTrackMissing)
        );
        assert_eq!(
            urls.iter().map(|(format, _)| *format).collect::<Vec<_>>(),
            ["flac", "flac", "m4a", "mp3"]
        );
        assert_eq!(urls[0].1.as_str(), "https://ok1.vkuser.net/?sig=flac");
        assert_eq!(
            candidates("123_456", response),
            Err(AudioError::VkTrackMissing)
        );
        assert_eq!(
            candidates(
                "-123_456",
                br#"{"code":200,"data":[{"owner_id":-123,"id":456,"content_restricted":true}]}"#,
            ),
            Err(AudioError::VkTrackRestricted)
        );
        assert_eq!(
            candidates("-123_456", br#"{"code":200,"data":[]}"#),
            Err(AudioError::VkTrackMissing)
        );
        assert_eq!(api_error(400), AudioError::VkLinkRejected);
        assert_eq!(api_error(404), AudioError::VkTrackMissing);
    }

    #[test]
    fn distinguishes_api_errors_from_invalid_success_payloads() {
        assert_eq!(
            candidates("-123_456", br#"{"code":429,"data":null}"#),
            Err(AudioError::CrawloraRateLimited)
        );
        assert_eq!(
            candidates(
                "-123_456",
                br#"{"code":503,"data":{"error":"unavailable"}}"#
            ),
            Err(AudioError::CrawloraUnavailable)
        );
        assert_eq!(
            candidates("-123_456", br#"{"code":200,"data":null}"#),
            Err(AudioError::CrawloraUnavailable)
        );
    }

    #[test]
    fn environment_key_is_validated_and_sensitive() {
        assert_eq!(key_header(""), Err(AudioError::CrawloraKeyRequired));
        assert_eq!(key_header("bad\nkey"), Err(AudioError::CrawloraAuthFailed));
        let header = key_header("synthetic-key").unwrap();
        assert!(header.is_sensitive());
        assert_eq!(header.to_str().unwrap(), "synthetic-key");
    }

    #[test]
    fn only_approved_https_media_origins() {
        for value in [
            "https://vkuser.net.evil.test/audio",
            "https://vkuser.net@evil.test/audio",
            "http://vkuser.net/audio",
            "https://vkuser.net:444/audio",
            "https://127.0.0.1/audio",
        ] {
            assert!(media_url(value).is_none());
        }
        assert!(media_url("https://vd1.okcdn.ru/?sig=example").is_some());
        assert_eq!(api_error(429), AudioError::CrawloraRateLimited);
        assert_eq!(api_error(401), AudioError::CrawloraAuthFailed);
    }
}
