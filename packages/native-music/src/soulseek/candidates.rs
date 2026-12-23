use super::{valid_id, MAX_AUDIO};
use crate::{ExternalTrack, MusicProvider};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Peer {
    username: String,
    #[serde(default)]
    has_free_upload_slot: bool,
    #[serde(default)]
    queue_length: u32,
    #[serde(default)]
    upload_speed: u64,
    #[serde(default)]
    files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    filename: String,
    size: u64,
    length: Option<u64>,
    bit_rate: Option<u32>,
    bit_depth: Option<u32>,
    sample_rate: Option<u32>,
}

#[derive(Clone)]
pub(super) struct Candidate {
    pub username: String,
    pub filename: String,
    pub size: u64,
    pub duration_ms: u64,
    pub extension: String,
    pub quality: u64,
}
static CACHE: Mutex<VecDeque<(String, Candidate, Instant)>> = Mutex::new(VecDeque::new());

fn clean(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn audio_extension(value: &str) -> Option<&'static str> {
    Some(match value.to_ascii_lowercase().as_str() {
        "flac" => "flac",
        "wav" => "wav",
        "alac" => "alac",
        "m4a" => "m4a",
        "mp3" => "mp3",
        "opus" => "opus",
        "ogg" => "ogg",
        "aac" => "aac",
        _ => return None,
    })
}

fn strip_number(stem: &str) -> &str {
    let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits) && stem[digits..].starts_with([' ', '-', '.', '_']) {
        stem[digits..].trim_start_matches([' ', '-', '.', '_'])
    } else {
        stem
    }
}

fn credits(parts: &[&str], stem: &str) -> Option<(String, Vec<String>)> {
    let stem = strip_number(stem);
    // A credit must actually be present in the returned path/filename,
    // never copied from the search query or the peer's account name.
    if let Some((artist, title)) = stem.split_once(" - ") {
        if clean(artist, 200) && clean(title, 300) {
            return Some((title.trim().to_string(), vec![artist.trim().to_string()]));
        }
    }
    let artist = parts.get(parts.len().checked_sub(3)?)?;
    if clean(artist, 200) && clean(stem, 300) {
        Some((stem.to_string(), vec![artist.trim().to_string()]))
    } else {
        None
    }
}

fn candidate(peer: &Peer, file: &File) -> Option<(ExternalTrack, Candidate)> {
    if !clean(&peer.username, 500)
        || !clean(&file.filename, 2048)
        || !(1..=MAX_AUDIO).contains(&file.size)
    {
        return None;
    }
    let parts: Vec<_> = file
        .filename
        .split(['\\', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    if parts.iter().any(|part| matches!(*part, "." | "..")) {
        return None;
    }
    let (stem, ext) = parts.last()?.rsplit_once('.')?;
    let extension = audio_extension(ext)?;
    let duration_ms = file.length?.checked_mul(1000)?;
    if !(1..=1_205_000).contains(&duration_ms) {
        return None;
    }
    let (title, artists) = credits(&parts, stem)?;
    let tier = match extension {
        "flac" => 4,
        "wav" | "alac" => 3,
        "m4a" | "opus" | "ogg" | "aac" | "mp3" => 2,
        _ => 0,
    };
    // Prefer lossless FLAC, then advertised resolution/bitrate. Actual
    // container and duration are measured after acquisition by MeowWave.
    let quality = tier * 1_000_000_000_000
        + u64::from(file.bit_depth.unwrap_or(0).min(64)) * 1_000_000_000
        + u64::from(file.sample_rate.unwrap_or(0).min(384_000)) * 1000
        + u64::from(file.bit_rate.unwrap_or(0).min(999));
    let hash =
        Sha256::digest(serde_json::to_vec(&(&peer.username, &file.filename, file.size)).ok()?);
    let id: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    let track = ExternalTrack {
        provider: MusicProvider::Soulseek,
        external_id: id,
        title,
        channel: None,
        artists,
        duration_ms: Some(duration_ms),
    };
    Some((
        track,
        Candidate {
            username: peer.username.clone(),
            filename: file.filename.clone(),
            size: file.size,
            duration_ms,
            extension: extension.to_string(),
            quality,
        },
    ))
}

pub(super) fn collect(peers: Vec<Peer>) -> Vec<ExternalTrack> {
    let mut results = Vec::new();
    for peer in peers.into_iter().take(80) {
        for file in peer.files.iter().take(400) {
            if results.len() >= 400 {
                break;
            }
            if let Some((track, candidate)) = candidate(&peer, file) {
                results.push((
                    track,
                    candidate,
                    peer.has_free_upload_slot,
                    peer.queue_length,
                    peer.upload_speed,
                ));
            }
        }
    }
    results.sort_by_key(|(_, candidate, free, queue, speed)| {
        (
            std::cmp::Reverse(candidate.quality),
            std::cmp::Reverse(*free),
            *queue,
            std::cmp::Reverse(*speed),
        )
    });
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    cache.retain(|(_, _, time)| now.duration_since(*time) < Duration::from_secs(600));
    let mut tracks = Vec::new();
    for (track, candidate, _, _, _) in results {
        if tracks
            .iter()
            .any(|x: &ExternalTrack| x.external_id == track.external_id)
        {
            continue;
        }
        cache.retain(|(id, _, _)| id != &track.external_id);
        cache.push_back((track.external_id.clone(), candidate, now));
        while cache.len() > 1200 {
            cache.pop_front();
        }
        tracks.push(track);
    }
    tracks
}

pub(super) fn get(id: &str) -> Option<Candidate> {
    if !valid_id(id) {
        return None;
    }
    let now = Instant::now();
    CACHE
        .lock()
        .ok()?
        .iter()
        .find(|(key, _, time)| key == id && now.duration_since(*time) < Duration::from_secs(600))
        .map(|(_, value, _)| value.clone())
}
