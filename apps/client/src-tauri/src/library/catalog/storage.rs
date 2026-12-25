//! Native-only direct Storage download. A failed transfer is discarded whole;
//! it never resumes against another asset or exposes a ticket to the webview.
use crate::library::local_profile::{profile_scope, ProfileScope};
use std::{io::Write, time::Duration};

use meowwave_native_music::audio_provenance::{
    AudioOrigin, AudioProvenance, Delivery, MeasuredAudio,
};
use reqwest::{header, Client, StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    super::{api::server_url, profile_db::profile_path, AuthClient},
    Recording,
};
use crate::{audio::AudioError, music::PreparedAudio};

#[derive(Deserialize)]
struct Reply {
    grant: Option<Grant>,
    #[serde(default)]
    pending: bool,
}

#[derive(Deserialize)]
struct Grant {
    ticket: String,
    endpoint: String,
    object_key: String,
    size_bytes: u64,
    mime_type: String,
    duration_ms: Option<i64>,
    origin: Option<AudioOrigin>,
    measured_audio: Option<MeasuredAudio>,
    #[serde(default)]
    local_file: bool,
    #[serde(default)]
    declared_import_origin: Option<String>,
    #[serde(default)]
    storage_class: Option<String>,
}

pub(crate) struct SharedAudio {
    pub(crate) digest: String,
    pub(crate) audio: PreparedAudio,
    pub(crate) recording: Uuid,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) duration_ms: i64,
    pub(crate) scope: ProfileScope,
    pub(crate) provenance: AudioProvenance,
}

fn digest_bytes(value: &str) -> Option<Vec<u8>> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    (0..64)
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect()
}

fn object_url(endpoint: &str, digest: &str, cache: bool) -> Option<Url> {
    digest_bytes(digest)?;
    let endpoint = server_url(endpoint).ok()?;
    if endpoint.path() != "/" {
        return None;
    }
    let kind = if cache { "cache" } else { "audio" };
    endpoint.join(&format!("v1/objects/{kind}/{digest}")).ok()
}

async fn transfer(
    grant: Grant,
    byte_budget: u64,
    progress: &impl Fn(u64) -> bool,
) -> Option<PreparedAudio> {
    let extension = match grant.mime_type.as_str() {
        "audio/mp4" => "m4a",
        "audio/flac" => "flac",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/aac" => "aac",
        "audio/ogg" => "ogg",
        _ => return None,
    };
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.len() > 4096
        || grant.size_bytes == 0
        || grant.size_bytes > byte_budget
        || i64::try_from(grant.size_bytes).is_err()
        || !progress(0)
    {
        return None;
    }
    let cache = grant.storage_class.as_deref() == Some("cache");
    let url = object_url(&grant.endpoint, &grant.object_key, cache)?;
    let expected = digest_bytes(&grant.object_key)?;
    let etag = format!("\"{}\"", grant.object_key);
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .read_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(300))
        .build()
        .ok()?;
    let mut response = http
        .get(url)
        .bearer_auth(ticket.as_str())
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::OK
        || response.content_length() != Some(grant.size_bytes)
        || response.headers().get(header::ETAG)?.to_str().ok()? != etag
        || response
            .headers()
            .get(header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            != grant.mime_type
    {
        return None;
    }
    let directory = tempfile::Builder::new()
        .prefix("meowwave-shared-")
        .tempdir()
        .ok()?;
    if !crate::library::local_audio::auto_download::free_bytes(directory.path())
        .is_some_and(|free| free >= grant.size_bytes)
    {
        return None;
    }
    let path = directory.path().join(format!("audio.{extension}"));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    let mut hash = Sha256::new();
    let mut size = 0_u64;
    while let Some(chunk) = response.chunk().await.ok()? {
        size = size.checked_add(chunk.len() as u64)?;
        if size > grant.size_bytes || !progress(size) {
            return None;
        }
        hash.update(&chunk);
        file.write_all(&chunk).ok()?;
    }
    if size != grant.size_bytes || hash.finalize().as_slice() != expected.as_slice() {
        return None;
    }
    file.flush().ok()?;
    drop(file);
    Some(PreparedAudio {
        path,
        directory,
        expected_duration_ms: None,
    })
}

// Check the read capability only; do not request the object or persist the ticket.
pub(crate) async fn has_available(state: &AuthClient, recording: Uuid) -> bool {
    let mut current = state.lock_session().await;
    let Some(session) = current
        .as_mut()
        .filter(|session| session.can_read_offline())
    else {
        return false;
    };
    let reply: Result<Reply, _> = session
        .request_json(state, "v1/storage/read-ticket", 8192, |url| {
            state
                .http
                .post(url)
                .json(&serde_json::json!({"recording_id": recording}))
        })
        .await;
    reply.is_ok_and(|reply| reply.grant.is_some())
}

/// Distinguish an unavailable shared copy from a failed server request. An
/// explicit quality upgrade must not silently switch to client acquisition on
/// a transport error or after changing accounts.
#[cfg(windows)]
pub(crate) async fn ready_digest(
    state: &AuthClient,
    expected: &ProfileScope,
    recording: Uuid,
) -> Result<Option<String>, AudioError> {
    let mut current = state.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == expected.device
                && profile_path(&state.data_root, &session.origin, session.user.id) == expected.path
        })
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let reply: Reply = session
        .request_json(state, "v1/storage/read-ticket", 8192, |url| {
            state
                .http
                .post(url)
                .json(&serde_json::json!({"recording_id": recording}))
        })
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?;
    Ok(reply.grant.map(|grant| grant.object_key))
}

#[derive(Deserialize)]
struct ImprovementReply {
    job: Option<ImprovementJob>,
}

#[derive(Deserialize)]
pub(crate) struct ImprovementJob {
    pub(crate) status: String,
    pub(crate) error_code: Option<String>,
}

pub(crate) async fn improvement_status(
    state: &AuthClient,
    expected: &ProfileScope,
    op_id: &str,
) -> Result<Option<ImprovementJob>, AudioError> {
    let mut current = state.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == expected.device
                && profile_path(&state.data_root, &session.origin, session.user.id) == expected.path
        })
        .ok_or(AudioError::AudioProfileUnavailable)?;
    let path = format!("v1/storage/improvements/{op_id}");
    let reply: Result<ImprovementReply, _> = session
        .request_json(state, &path, 8192, |url| state.http.get(url))
        .await;
    // The durable outbox and the existing waiting deadline cover temporary
    // transport failure; never invent a terminal result from a failed poll.
    Ok(reply.ok().and_then(|reply| reply.job))
}

pub(crate) async fn fetch(
    state: &AuthClient,
    recording: Uuid,
    byte_budget: u64,
    progress: impl Fn(u64) -> bool,
) -> Result<Option<SharedAudio>, AudioError> {
    fetch_excluding(state, recording, byte_budget, None, &[], progress).await
}

/// Skip bytes already possessed or independently rejected by the client.
pub(crate) async fn fetch_excluding(
    state: &AuthClient,
    recording: Uuid,
    byte_budget: u64,
    expected_scope: Option<&ProfileScope>,
    excluded: &[String],
    progress: impl Fn(u64) -> bool,
) -> Result<Option<SharedAudio>, AudioError> {
    fetch_for(
        state,
        recording,
        byte_budget,
        expected_scope,
        excluded,
        progress,
        false,
    )
    .await
}

pub(crate) async fn fetch_playback(
    state: &AuthClient,
    recording: Uuid,
    expected_scope: &ProfileScope,
) -> Result<Option<SharedAudio>, AudioError> {
    // The generation-select in the playback controller cancels this wait
    // when the user chooses another track or changes profile.
    for attempt in 0..30 {
        match fetch_for(
            state,
            recording,
            i64::MAX as u64,
            Some(expected_scope),
            &[],
            |_| true,
            true,
        )
        .await
        {
            Ok(Some(shared)) => return Ok(Some(shared)),
            Ok(None) => {}
            Err(AudioError::ExternalAudioUnavailable) => return Ok(None),
            Err(error) => return Err(error),
        }
        if attempt < 29 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    Ok(None)
}

async fn fetch_for(
    state: &AuthClient,
    recording: Uuid,
    byte_budget: u64,
    expected_scope: Option<&ProfileScope>,
    excluded: &[String],
    progress: impl Fn(u64) -> bool,
    playback: bool,
) -> Result<Option<SharedAudio>, AudioError> {
    let (grant, track, scope) = {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())
            .ok_or(AudioError::AudioProfileUnavailable)?;
        let scope = ProfileScope {
            path: profile_path(&state.data_root, &session.origin, session.user.id),
            device: session.device,
        };
        if expected_scope.is_some_and(|expected| expected != &scope) {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let reply: Result<Reply, _> = session
            .request_json(
                state,
                if playback {
                    "v1/storage/playback-ticket"
                } else {
                    "v1/storage/read-ticket"
                },
                8192,
                |url| {
                    state.http.post(url).json(&serde_json::json!({
                        "recording_id": recording,
                    }))
                },
            )
            .await;
        let reply = match reply {
            Ok(reply) => reply,
            Err(_) if playback => return Err(AudioError::ExternalAudioUnavailable),
            Err(_) => return Ok(None),
        };
        let Some(grant) = reply.grant else {
            if playback && !reply.pending {
                return Err(AudioError::ExternalAudioUnavailable);
            }
            return Ok(None);
        };
        if !matches!(grant.storage_class.as_deref(), None | Some("permanent"))
            && !(playback && grant.storage_class.as_deref() == Some("cache"))
        {
            return Ok(None);
        }
        if excluded.contains(&grant.object_key) {
            return Ok(None);
        }
        let path = format!("v1/catalog/recordings/{recording}");
        let track: Result<Recording, _> = session
            .request_json(state, &path, 64 * 1024, |url| state.http.get(url))
            .await;
        let Ok(track) = track else {
            return Ok(None);
        };
        (grant, track, scope)
    };
    // Storage verified these exact bytes, including manually approved
    // local edits. Catalog duration is only a compatibility fallback.
    let Some(expected) = grant
        .duration_ms
        .and_then(|duration| u64::try_from(duration).ok())
        .filter(|duration| (1..=1_205_000).contains(duration))
        .or_else(|| {
            track
                .duration_ms
                .filter(|duration| (1..=1_200_000).contains(duration))
        })
    else {
        eprintln!("meowwave: shared audio has no verified duration");
        return Ok(None);
    };
    let provenance = AudioProvenance::new(Delivery::Storage, grant.origin.clone())
        .with_measured_audio(grant.measured_audio.clone())
        .with_local_file(grant.local_file, grant.declared_import_origin.as_deref());
    let digest = grant.object_key.clone();
    let Some(audio) = transfer(grant, byte_budget, &progress).await else {
        eprintln!("meowwave: shared audio transfer or digest verification failed");
        return Ok(None);
    };
    let path = audio.path.clone();
    let duration =
        tauri::async_runtime::spawn_blocking(move || crate::downloads::inspect(&path, expected))
            .await;
    let Ok(Ok(duration_ms)) = duration else {
        eprintln!("meowwave: shared audio format or duration verification failed");
        return Ok(None);
    };
    if profile_scope(state)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?
        != scope
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    Ok(Some(SharedAudio {
        digest,
        audio,
        recording: track.id,
        title: track.title,
        artist: track.artists.first().map(|artist| artist.name.clone()),
        duration_ms,
        scope,
        provenance,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_url_is_digest_only_and_rejects_untrusted_transport() {
        let digest = "a".repeat(64);
        assert_eq!(
            object_url("https://storage.example", &digest, false)
                .unwrap()
                .as_str(),
            format!("https://storage.example/v1/objects/audio/{digest}")
        );
        assert!(object_url("http://127.0.0.1:8788", &digest, false).is_some());
        assert_eq!(
            object_url("https://storage.example", &digest, true)
                .unwrap()
                .path(),
            format!("/v1/objects/cache/{digest}")
        );
        assert!(object_url("http://storage.example", &digest, false).is_none());
        assert!(object_url("https://storage.example/other", &digest, false).is_none());
        assert!(object_url("https://user:secret@storage.example", &digest, false).is_none());
        assert!(object_url("https://storage.example", "../secret", false).is_none());
    }
}
