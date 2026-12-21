//! AI-first decisions: the AI is the priority decision-maker, the program
//! validates identifiers and bounds, and any failure keeps the algorithm.
use std::time::Duration;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use uuid::Uuid;

use super::{cache, cache_key, openai, Settings, RECORD_TIMEOUT, TASK_TIMEOUT};
use crate::metadata::{
    deezer::{DiscoveryAlbum, DiscoveryArtist},
    resolver::Evidence,
    Recording,
};

const RECORDING_SYSTEM: &str = "You match music recordings across sources. Given one local recording and candidate MusicBrainz recordings, decide whether a candidate is the same recording. Use identifiers, titles, artist credits, durations and version markers as evidence; a live, acoustic, remix, cover or instrumental variant of the same song is a different recording. Verdict: \"match\" only when the evidence clearly proves the same recording, \"review\" when it is likely but a human should confirm, \"none\" when no candidate is the same recording. Reply with JSON only: {\"verdict\":\"match|review|none\",\"mbid\":\"MBID of the chosen candidate or null\",\"confidence\":number between 0 and 1,\"evidence\":\"one short sentence\"}. Choose mbid only from the provided candidates.";
const ARTIST_SYSTEM: &str = "You identify artists across music sources. Given two artist profiles from different sources, decide whether they are the same artist. Names may be localized, transliterated or spelled differently; weigh the known names and release counts. Reply with JSON only: {\"same_artist\":boolean,\"evidence\":\"one short sentence\"}.";
const ALBUM_SYSTEM: &str = "You identify album releases across music sources. Given two album cards, decide whether they are the same album; different editions or localizations of one album count as the same. Reply with JSON only: {\"duplicate\":boolean,\"evidence\":\"one short sentence\"}.";

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct RecordingDecision {
    verdict: String,
    mbid: Option<Uuid>,
    #[serde(default)]
    confidence: f64,
    #[serde(default)]
    evidence: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct SameArtistDecision {
    same_artist: bool,
    #[serde(default)]
    evidence: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct DuplicateDecision {
    duplicate: bool,
    #[serde(default)]
    evidence: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum RecordingVerdict {
    Verified { mbid: Uuid, confidence: f64 },
    Review { mbid: Uuid, confidence: f64 },
    Unmatched,
}

/// A bounded, cached AI decision. `None` means: disabled, unavailable,
/// invalid or failed — the caller keeps its own algorithm.
async fn decide<T>(
    db: &SqlitePool,
    settings: &Settings,
    task: &'static str,
    system: &str,
    request: Value,
    timeout: Duration,
) -> Option<T>
where
    T: DeserializeOwned + Serialize,
{
    if !settings.usable() {
        return None;
    }
    let model = settings.model.as_deref()?.trim();
    let key = cache_key(model, task, &request);
    let now = crate::auth::now_ms()?;
    if let Some(hit) = cache::get(db, &key, now).await {
        if crate::metadata::debug_enabled() {
            eprintln!("ai {task}: cache hit");
        }
        return Some(hit);
    }
    match openai::chat::<T>(settings, task, system, request, timeout).await {
        Ok(value) => {
            if let Ok(payload) = serde_json::to_value(&value) {
                cache::put(db, &key, &payload, now).await;
            }
            Some(value)
        }
        Err(error) => {
            if crate::metadata::debug_enabled() {
                eprintln!("ai {task}: {} — keeping the algorithm", error.reason());
            }
            None
        }
    }
}

/// Record matching over the full candidate set: the AI also sees candidates
/// the conservative algorithm excludes. The MBID must be one of the candidates.
pub(crate) async fn recording(
    db: &SqlitePool,
    settings: &Settings,
    evidence: &Evidence<'_>,
    candidates: &[Recording],
) -> Option<RecordingVerdict> {
    if candidates.is_empty() {
        return None;
    }
    let request = json!({
        "recording": {
            "title": evidence.title,
            "artists": evidence.artists,
            "duration_ms": evidence.duration_ms,
            "version": evidence.version,
        },
        "candidates": candidates.iter().map(|candidate| json!({
            "mbid": candidate.id.to_string(),
            "title": candidate.title,
            "disambiguation": candidate.disambiguation,
            "duration_ms": candidate.length,
            "artists": candidate.artist_credit.iter()
                .map(|credit| credit.name.as_str())
                .collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    let decision: RecordingDecision = decide(
        db,
        settings,
        "recording-match",
        RECORDING_SYSTEM,
        request,
        RECORD_TIMEOUT,
    )
    .await?;
    if !matches!(decision.verdict.as_str(), "match" | "review" | "none") {
        return None;
    }
    match decision.verdict.as_str() {
        "match" | "review" => {
            let mbid = decision
                .mbid
                .filter(|mbid| candidates.iter().any(|candidate| candidate.id == *mbid))?;
            let confidence = decision.confidence.clamp(0.0, 1.0);
            Some(if decision.verdict == "match" && confidence >= 0.7 {
                RecordingVerdict::Verified { mbid, confidence }
            } else {
                RecordingVerdict::Review { mbid, confidence }
            })
        }
        _ => Some(RecordingVerdict::Unmatched),
    }
}

/// Cross-source artist identity for pairs the programmatic proof could not
/// settle. The AI only confirms or separates; invariants stay with the program.
pub(crate) async fn artist(
    db: &SqlitePool,
    settings: &Settings,
    left: &DiscoveryArtist,
    left_source: &str,
    right: &DiscoveryArtist,
    right_source: &str,
) -> Option<bool> {
    let request = json!({
        "left": { "name": left.name, "source": left_source, "release_count": left.release_count },
        "right": { "name": right.name, "source": right_source, "release_count": right.release_count },
    });
    let decision: SameArtistDecision = decide(
        db,
        settings,
        "artist-identity",
        ARTIST_SYSTEM,
        request,
        TASK_TIMEOUT,
    )
    .await?;
    Some(decision.same_artist)
}

/// Album deduplication when programmatic proof is absent or inconclusive.
pub(crate) async fn album(
    db: &SqlitePool,
    settings: &Settings,
    left: &DiscoveryAlbum,
    right: &DiscoveryAlbum,
) -> Option<bool> {
    let request = json!({ "left": album_facts(left), "right": album_facts(right) });
    let decision: DuplicateDecision = decide(
        db,
        settings,
        "album-dedup",
        ALBUM_SYSTEM,
        request,
        TASK_TIMEOUT,
    )
    .await?;
    Some(decision.duplicate)
}

fn album_facts(album: &DiscoveryAlbum) -> Value {
    json!({
        "title": album.title,
        "artist": album.artist.as_ref().map(|artist| artist.name.as_str()),
        "release_date": album.release_date,
        "release_type": album.release_type,
    })
}
