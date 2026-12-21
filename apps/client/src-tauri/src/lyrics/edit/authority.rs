//! Construct trusted edit scope from the native profile and verified original.
use std::{
    collections::VecDeque,
    fmt::Write as _,
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime},
};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    auth::AuthClient,
    library::{local_audio, local_profile::LocalProfile},
    lyrics::{
        alignment, cache, commands::variants::Variant, provider::LyricsProvider,
        service::LyricsService, LyricsQuery, LyricsText,
    },
};

use super::ledger::{Scope, Source};

const MAX_MEMO: usize = 32;
const MEMO_TTL: Duration = Duration::from_secs(120);

fn digest_string(bytes: &[u8]) -> String {
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

#[derive(Clone, Eq, PartialEq)]
struct Asset {
    owner: Uuid,
    path: PathBuf,
    size: i64,
    hash: Vec<u8>,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

type VerifiedMemo = VecDeque<(Asset, Instant)>;
static VERIFIED: LazyLock<Mutex<VerifiedMemo>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

impl Asset {
    async fn read(profile: &mut LocalProfile<'_>, recording: Uuid) -> Option<Self> {
        let (size, hash): (i64, Vec<u8>) =
            sqlx::query_as("SELECT size_bytes,sha256 FROM managed_audio WHERE recording_id=?")
                .bind(recording.to_string())
                .fetch_optional(&mut profile.database)
                .await
                .ok()??;
        if size <= 0 || hash.len() != 32 {
            return None;
        }
        let path = local_audio::lyrics::audio_path(&mut profile.database, &profile.path, recording)
            .await?;
        let stat = std::fs::symlink_metadata(&path).ok()?;
        let created = stat.created().ok();
        let modified = stat.modified().ok();
        Some(Self {
            owner: profile.scope.import_scope(),
            path,
            size,
            hash,
            created,
            modified,
        })
    }

    fn verified(&self) -> bool {
        // A cached proof applies only to the same file identity, registry hash,
        // timestamps and profile. Do not rehash a large file on every +/- click.
        let cacheable = self.created.is_some() && self.modified.is_some();
        if cacheable
            && VERIFIED.lock().is_ok_and(|cache| {
                cache
                    .iter()
                    .any(|(asset, time)| asset == self && time.elapsed() < MEMO_TTL)
            })
        {
            return true;
        }
        let identical = local_audio::managed::digest(&self.path)
            .is_ok_and(|(size, hash)| size == self.size && hash == self.hash);
        if identical && cacheable {
            if let Ok(mut cache) = VERIFIED.lock() {
                cache.retain(|(asset, time)| asset != self && time.elapsed() < MEMO_TTL);
                if cache.len() >= MAX_MEMO {
                    cache.pop_front();
                }
                cache.push_back((self.clone(), Instant::now()));
            }
        }
        identical
    }
}

enum ExactSource {
    Lrclib(String),
    LocalAlignment(String),
}

fn exact_source(variant: &str) -> Option<ExactSource> {
    let (source, id) = variant.split_once(':')?;
    if id.len() != 64
        || !id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    match source {
        "lrclib" => Some(ExactSource::Lrclib(id.to_owned())),
        "local_alignment" => Some(ExactSource::LocalAlignment(id.to_owned())),
        _ => None,
    }
}

async fn original(
    profile: &mut LocalProfile<'_>,
    service: &LyricsService,
    recording: Uuid,
    query: &LyricsQuery,
    source: &ExactSource,
    requested: &str,
) -> Option<LyricsText> {
    if matches!(source, ExactSource::LocalAlignment(_)) {
        return alignment::editable_original(profile, service, recording, query, requested).await;
    }
    let policy = service.adapter.policy();
    let mut allowed = cache::read_variants(profile, recording, policy, query).await;
    if let Some(base) = cache::read_durable_candidate(profile, recording, policy, query).await {
        allowed.insert(0, base);
    }
    for base in allowed {
        // Match the exact DTO produced by the stored LRCLIB candidate. Do not
        // accept the renderer's text or allow a provider name to assert rights.
        for stripped in [false, true] {
            let candidate = crate::lyrics::provider::ResolvedLyrics {
                text: base.text.clone(),
                metadata: base.metadata.clone(),
                // Variant::new only parses this field for ephemeral TTML.
                original: String::new(),
            };
            let view = Variant::new("lrclib", candidate, true, stripped, query);
            if let Some(text) = view.original_for_edit(requested) {
                return Some(text);
            }
        }
    }
    None
}

pub(super) async fn resolve<'a>(
    auth: &'a AuthClient,
    service: &LyricsService,
    recording: Uuid,
    query: &LyricsQuery,
    variant: &str,
) -> Result<Option<(LocalProfile<'a>, Scope)>, &'static str> {
    let Some(source) = exact_source(variant) else {
        return Ok(None);
    };
    if recording.is_nil() || query.title.len() > 512 || query.artist.len() > 512 {
        return Err("INVALID_INPUT");
    }
    let mut profile = LocalProfile::open(auth, None)
        .await
        .map_err(|_| "STORAGE_UNAVAILABLE")?;
    let session = profile.scope.clone();
    let Some(asset) = Asset::read(&mut profile, recording).await else {
        return Ok(None);
    };
    drop(profile);
    let worker_asset = asset.clone();
    if !tauri::async_runtime::spawn_blocking(move || worker_asset.verified())
        .await
        .unwrap_or(false)
    {
        return Ok(None);
    }
    let mut profile = LocalProfile::open(auth, Some(&session))
        .await
        .map_err(|_| "STORAGE_UNAVAILABLE")?;
    if Asset::read(&mut profile, recording).await.as_ref() != Some(&asset) {
        return Ok(None);
    }
    let Some(immutable) = original(&mut profile, service, recording, query, &source, variant).await
    else {
        return Ok(None);
    };
    let audio_hash = digest_string(&asset.hash);
    let (source, variant_hash) = match source {
        ExactSource::Lrclib(id) => (Source::Lrclib, id),
        ExactSource::LocalAlignment(id) => (Source::LocalAlignment, id),
    };
    let proof = serde_json::to_vec(&(
        "lyrics_edit_v1",
        session.import_scope(),
        recording,
        &audio_hash,
        variant,
        query.version_kind.as_deref().unwrap_or("original"),
        &immutable,
    ))
    .map_err(|_| "INVALID_INPUT")?;
    let key = digest_string(&Sha256::digest(proof));
    Ok(Some((
        profile,
        Scope {
            key,
            recording_id: recording,
            audio_hash,
            variant_hash,
            source,
            line_count: immutable.lines.len(),
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ephemeral_provider_even_with_a_valid_digest_shape() {
        let reference = "a".repeat(64);
        assert!(exact_source(&format!("lrc_red:{reference}")).is_none());
        assert!(exact_source(&format!("lrclib:{reference}")).is_some());
        assert!(exact_source(&format!("local_alignment:{reference}")).is_some());
        assert!(exact_source(&format!("lrclib:{}", "G".repeat(64))).is_none());
        assert!(exact_source("lrclib:1234").is_none());
    }
}
