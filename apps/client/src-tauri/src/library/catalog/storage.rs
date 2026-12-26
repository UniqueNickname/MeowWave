//! Native-only direct Storage download, with bounded same-object Range retries.
//! No read ticket or partially verified audio is exposed to the webview.
pub(crate) mod external;
#[cfg(windows)]
pub(crate) mod recovery;
mod transfer;
use transfer::transfer;

use crate::library::local_profile::{profile_scope, ProfileScope};
use std::time::Duration;

use meowwave_native_music::audio_provenance::{
    AudioOrigin, AudioProvenance, Delivery, MeasuredAudio,
};
use reqwest::Url;
use serde::Deserialize;
use uuid::Uuid;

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
    #[serde(default)]
    error_code: Option<String>,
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

pub(crate) fn digest_bytes(value: &str) -> Option<Vec<u8>> {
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
    #[serde(default)]
    pub(crate) provider: Option<meowwave_native_music::MusicProvider>,
    #[serde(default)]
    pub(crate) stage: Option<meowwave_native_music::source_statistics::StorageProgressStage>,
    #[serde(default)]
    pub(crate) bytes: Option<u64>,
}

pub(crate) async fn improvement_status(
    state: &AuthClient,
    expected: &ProfileScope,
    op_id: &str,
) -> Result<Option<ImprovementJob>, AudioError> {
    operation_status(state, expected, op_id, "improvements").await
}

pub(crate) async fn download_status(
    state: &AuthClient,
    expected: &ProfileScope,
    op_id: &str,
) -> Result<Option<ImprovementJob>, AudioError> {
    operation_status(state, expected, op_id, "downloads").await
}

pub(crate) async fn download_statuses(
    state: &AuthClient,
    expected: &ProfileScope,
    op_ids: &[String],
) -> Result<std::collections::BTreeMap<String, ImprovementJob>, AudioError> {
    #[derive(Deserialize)]
    struct BatchReply {
        jobs: std::collections::BTreeMap<String, ImprovementJob>,
    }
    let mut result = std::collections::BTreeMap::new();
    for chunk in op_ids.chunks(512) {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|session| {
                session.can_read_offline()
                    && session.device == expected.device
                    && profile_path(&state.data_root, &session.origin, session.user.id)
                        == expected.path
            })
            .ok_or(AudioError::AudioProfileUnavailable)?;
        let reply: Result<BatchReply, _> = session
            .request_json(state, "v1/storage/downloads/status", 256 * 1024, |url| {
                state
                    .http
                    .post(url)
                    .json(&serde_json::json!({"op_ids":chunk}))
            })
            .await;
        if let Ok(reply) = reply {
            result.extend(reply.jobs);
        }
    }
    Ok(result)
}

async fn operation_status(
    state: &AuthClient,
    expected: &ProfileScope,
    op_id: &str,
    kind: &str,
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
    let path = format!("v1/storage/{kind}/{op_id}");
    let reply: Result<ImprovementReply, _> = session
        .request_json(state, &path, 8192, |url| state.http.get(url))
        .await;
    // The durable outbox and the existing waiting deadline cover temporary
    // transport failure; never invent a terminal result from a failed poll.
    Ok(reply.ok().and_then(|reply| reply.job))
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
        FetchMode::Improvement,
    )
    .await
}

pub(crate) async fn fetch_download(
    state: &AuthClient,
    recording: Uuid,
    byte_budget: u64,
    scope: &ProfileScope,
    operation_id: Option<&str>,
    progress: impl Fn(u64) -> bool,
) -> Result<Option<SharedAudio>, AudioError> {
    fetch_for(
        state,
        recording,
        byte_budget,
        Some(scope),
        &[],
        progress,
        FetchMode::Download(operation_id),
    )
    .await
}

#[derive(Clone, Copy)]
enum FetchMode<'a> {
    Playback,
    Improvement,
    Download(Option<&'a str>),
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
            FetchMode::Playback,
        )
        .await
        {
            Ok(Some(shared)) => return Ok(Some(shared)),
            Ok(None) => {}
            Err(error) => return Err(error),
        }
        if attempt < 29 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    Err(AudioError::PlaybackStoragePending)
}

async fn fetch_for(
    state: &AuthClient,
    recording: Uuid,
    byte_budget: u64,
    expected_scope: Option<&ProfileScope>,
    excluded: &[String],
    progress: impl Fn(u64) -> bool,
    mode: FetchMode<'_>,
) -> Result<Option<SharedAudio>, AudioError> {
    let playback = matches!(mode, FetchMode::Playback);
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
            if playback {
                if matches!(
                    reply.error_code.as_deref(),
                    Some("AUTH_REQUIRED" | "MONOCHROME_AUTH_REQUIRED")
                ) {
                    return Err(AudioError::ExternalProviderAuthenticationRequired);
                }
                if !reply.pending {
                    return Err(match reply.error_code.as_deref() {
                        Some("INVALID_MEDIA") => AudioError::AudioFormatUnsupported,
                        Some("SOURCE_UNAVAILABLE") => AudioError::ExternalSourceMissing,
                        _ => AudioError::ExternalAudioUnavailable,
                    });
                }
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
    // Only ordinary permanent downloads are restartable. Playback and explicit
    // improvements have distinct authorization/lifecycle and remain ephemeral.
    let receipt = if let FetchMode::Download(operation_id) = mode {
        Some(recovery::Receipt {
            device: scope.device,
            operation_id: operation_id.map(str::to_owned),
            requested: recording,
            recording: track.id,
            title: track.title.clone(),
            artist: track.artists.first().map(|artist| artist.name.clone()),
            object_key: digest.clone(),
            size_bytes: grant.size_bytes,
            mime_type: grant.mime_type.clone(),
            expected_ms: expected,
            provenance: provenance.clone(),
        })
    } else {
        None
    };
    let stage = receipt.as_ref().map(|receipt| (&scope, receipt));
    let Some(audio) = transfer(grant, byte_budget, &progress, stage).await else {
        eprintln!("meowwave: shared audio transfer or digest verification failed");
        return Ok(None);
    };
    let path = audio.path.clone();
    let duration =
        tauri::async_runtime::spawn_blocking(move || crate::downloads::inspect(&path, expected))
            .await;
    let duration_ms = match duration {
        Ok(Ok(value)) => value,
        failed => {
            eprintln!("meowwave: shared audio format or duration verification failed");
            recovery::retire(&scope, audio.directory.path());
            if matches!(mode, FetchMode::Download(_)) {
                return Err(failed
                    .ok()
                    .and_then(Result::err)
                    .unwrap_or(AudioError::AudioFormatUnsupported));
            }
            return Ok(None);
        }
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
pub(crate) mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    pub(crate) fn hex_digest(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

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
