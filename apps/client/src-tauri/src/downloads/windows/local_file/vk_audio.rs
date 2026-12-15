//! Explicit VK download using a legitimately issued audio-capable token.
//! Never extracts web session credentials, rewrites streams or registers remote sources.
use std::time::Duration;

use reqwest::{redirect::Policy, Client, Response};
use serde::Deserialize;
use url::Url;

use super::*;

const API: &str = "https://api.vk.com/method/audio.getById";
const API_LIMIT: usize = 64 * 1024;

pub(super) fn token() -> Result<String, AudioError> {
    std::env::var("MEOWWAVE_VK_AUDIO_TOKEN")
        .ok()
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 4096
                && !value.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        })
        .ok_or(AudioError::ExternalProviderAuthenticationRequired)
}

#[derive(Deserialize)]
struct Track {
    owner_id: i64,
    id: i64,
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Tracks {
    List(Vec<Track>),
    Items { items: Vec<Track> },
}

#[derive(Deserialize)]
struct Reply {
    response: Option<Tracks>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct ApiError {
    error_code: i64,
}

fn media_url(value: &str) -> Result<Url, AudioError> {
    let url = Url::parse(value).map_err(|_| AudioError::ExternalAudioUnavailable)?;
    let trusted = url.host_str().is_some_and(|host| {
        ["vkuseraudio.net", "userapi.com", "vkuser.net"]
            .into_iter()
            .any(|domain| {
                host == domain
                    || host
                        .strip_suffix(domain)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            })
    });
    if url.scheme() != "https"
        || !trusted
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !url.path().to_ascii_lowercase().ends_with(".mp3")
        || url.fragment().is_some()
    {
        return Err(AudioError::ExternalAudioUnavailable);
    }
    Ok(url)
}

fn parse_reply(id: &str, body: &[u8]) -> Result<Url, AudioError> {
    let reply: Reply =
        serde_json::from_slice(body).map_err(|_| AudioError::ExternalProviderUnavailable)?;
    if let Some(error) = reply.error {
        return Err(match error.error_code {
            5 | 7 | 15 | 27 | 28 => AudioError::ExternalProviderAuthenticationRequired,
            100 | 113 => AudioError::ExternalSourceMissing,
            _ => AudioError::ExternalProviderUnavailable,
        });
    }
    let tracks = match reply.response {
        Some(Tracks::List(tracks) | Tracks::Items { items: tracks }) => tracks,
        None => return Err(AudioError::ExternalSourceMissing),
    };
    let mut exact = tracks
        .into_iter()
        .filter(|track| format!("{}_{}", track.owner_id, track.id) == id);
    let track = exact.next().ok_or(AudioError::ExternalSourceMissing)?;
    if exact.next().is_some() {
        return Err(AudioError::ExternalSourceMissing);
    }
    media_url(
        track
            .url
            .as_deref()
            .ok_or(AudioError::ExternalAudioUnavailable)?,
    )
}

fn checked_response(response: Response) -> Result<Response, AudioError> {
    match response.status().as_u16() {
        200 => Ok(response),
        401 | 403 => Err(AudioError::ExternalProviderAuthenticationRequired),
        404 => Err(AudioError::ExternalSourceMissing),
        _ => Err(AudioError::ExternalProviderUnavailable),
    }
}

async fn resolve(client: &Client, id: &str, job: &Job) -> Result<Url, AudioError> {
    if !crate::downloads::local_file::valid_vk_audio_id(id) {
        return Err(AudioError::ExternalSourceMissing);
    }
    let body = {
        let token = token()?;
        let mut encoder = url::form_urlencoded::Serializer::new(String::new());
        encoder
            .append_pair("access_token", &token)
            .append_pair("audios", id)
            .append_pair("v", "5.199");
        encoder.finish()
    };
    let mut response = checked_response(
        client
            .post(API)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await
            .map_err(|_| AudioError::ExternalProviderUnavailable)?,
    )?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AudioError::ExternalProviderUnavailable)?
    {
        if !job.progress(0) {
            return Err(AudioError::DownloadCanceled);
        }
        if chunk.len() > API_LIMIT.saturating_sub(bytes.len()) {
            return Err(AudioError::ExternalProviderUnavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    parse_reply(id, &bytes)
}

async fn transfer(client: &Client, url: Url, audio: &Path, job: &Job) -> Result<(), AudioError> {
    let mut response = checked_response(
        client
            .get(url)
            .send()
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?,
    )?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !matches!(
        content_type.split(';').next().unwrap_or_default().trim(),
        "audio/mpeg" | "audio/mp3" | "application/octet-stream"
    ) {
        return Err(AudioError::AudioFormatUnsupported);
    }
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
        output
            .write_all(&chunk)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    }
    if size.is_some_and(|value| value != total) || !signature("mp3", &header) {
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
    let client = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|_| AudioError::ExternalProviderUnavailable)?;
    let url = resolve(&client, id, job).await?;
    job.advance(Phase::Downloading)?;
    let staging =
        tempfile::tempdir_in(directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let audio = staging.path().join("audio.mp3");
    transfer(&client, url, &audio, job).await?;
    verify_and_commit(auth, job, target, &audio, expected).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_only_exact_direct_mp3_from_vk_cdn() {
        let body = br#"{"response":[{"owner_id":-123,"id":456,"url":"https://audio.example.vkuseraudio.net/song.mp3"}]}"#;
        assert!(parse_reply("-123_456", body).is_ok());
        assert_eq!(
            parse_reply("123_456", body),
            Err(AudioError::ExternalSourceMissing)
        );
        assert_eq!(
            parse_reply("-123_456", br#"{"error":{"error_code":15}}"#),
            Err(AudioError::ExternalProviderAuthenticationRequired)
        );
        for value in [
            "https://vkuseraudio.net.evil.test/song.mp3",
            "https://userapi.com@evil.test/song.mp3",
            "http://vkuseraudio.net/song.mp3",
            "https://vkuseraudio.net:444/song.mp3",
            "https://vkuseraudio.net/index.m3u8",
            "https://127.0.0.1/song.mp3",
        ] {
            assert!(media_url(value).is_err());
        }
    }
}
