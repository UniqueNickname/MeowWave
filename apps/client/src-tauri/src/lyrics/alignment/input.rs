use std::{fmt::Write as _, path::PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{
    queue::{Failure, JobInput},
    runner,
};
use crate::{
    library::{local_audio, local_profile::LocalProfile},
    lyrics::{
        cache, provider::LyricsProvider, service::LyricsService, LyricsFormat, LyricsQuery,
        LyricsText,
    },
};

pub(super) const MAX_AUDIO_BYTES: u64 = 128 * 1024 * 1024;

pub(super) struct Input {
    pub(super) job: JobInput,
    pub(super) text: LyricsText,
    pub(super) path: PathBuf,
    pub(super) duration: u64,
}

pub(super) fn hash_bytes(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

pub(super) fn hex(data: &[u8]) -> String {
    let mut result = String::with_capacity(data.len() * 2);
    for byte in data {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

pub(super) async fn load(
    profile: &mut LocalProfile<'_>,
    service: &LyricsService,
    recording: Uuid,
    query: &LyricsQuery,
) -> Result<Input, Failure> {
    let policy = service.adapter.policy();
    // Deliberately read only the eligible durable LRCLIB cache; this neither
    // resolves a provider nor mirrors, recovers or changes a managed sidecar.
    let text = cache::read(&mut profile.database, recording, policy, Some(query))
        .await
        .map_err(|_| Failure::SourceUnavailable)?
        .ok_or(Failure::SourceUnavailable)?;
    if text.lines.len() > 180
        || text.lines.iter().map(|line| line.text.len()).sum::<usize>() > 8192
        || !text.lines.iter().any(|line| !line.text.trim().is_empty())
        || (text.format == LyricsFormat::Lrc
            && text.lines.iter().all(|line| line.timestamp_ms.is_none()))
    {
        return Err(Failure::UnsupportedText);
    }
    let (hash, size, duration): (Vec<u8>, i64, i64) = sqlx::query_as(
        "SELECT sha256,size_bytes,duration_ms FROM managed_audio WHERE recording_id=?",
    )
    .bind(recording.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(|_| Failure::AudioUnavailable)?
    .ok_or(Failure::AudioUnavailable)?;
    if hash.len() != 32
        || !(1..=MAX_AUDIO_BYTES as i64).contains(&size)
        || !(1..=runner::MAX_AUDIO_MS as i64).contains(&duration)
    {
        return Err(Failure::UnsupportedAudio);
    }
    let duration = duration as u64;
    if query
        .duration_ms
        .is_some_and(|expected| expected.abs_diff(duration) > 2000)
    {
        return Err(Failure::AudioChanged);
    }
    let path = local_audio::lyrics::audio_path(&mut profile.database, &profile.path, recording)
        .await
        .ok_or(Failure::AudioUnavailable)?;
    let serialized = serde_json::to_vec(&text).map_err(|_| Failure::InvalidInput)?;
    let job = JobInput {
        recording_id: recording,
        query: query.clone(),
        source_hash: hash_bytes(&serialized),
        audio_hash: hex(&hash),
    };
    Ok(Input {
        job,
        text,
        path,
        duration,
    })
}
