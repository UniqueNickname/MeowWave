//! Durable, adjacent lyric sidecars for registered audio objects. Only
//! metadata is reported to Server; bytes are served by signed read capability.
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use meowwave_native_music::lyrics::{
    lrclib::LrclibAdapter, service::LyricsService, LyricsError, LyricsFormat, LyricsQuery,
    StoredLyrics,
};
use meowwave_native_music::provider_registry::central::SourceSnapshot;
use reqwest::Client;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    connection::{decode, server_origin, Credentials},
    hash_file, safe_metadata, valid_digest, Result, Storage,
};

mod upload;

const LIMIT: usize = 2 * 1024 * 1024;
const MONTH_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Deserialize)]
struct Reply {
    target: Option<Target>,
}

#[derive(Deserialize)]
struct Target {
    asset_id: String,
    recording_id: String,
    audio_digest: String,
    query: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .unwrap_or(0)
}

async fn post<T: DeserializeOwned>(
    client: &Client,
    credentials: &Credentials,
    action: &str,
    input: &Value,
) -> Result<T> {
    let endpoint =
        server_origin(&credentials.server)?.join(&format!("v1/storage/lyrics/{action}"))?;
    let response = client
        .post(endpoint)
        .bearer_auth(&credentials.credential)
        .json(input)
        .send()
        .await?;
    if !response.status().is_success() {
        return Err("lyrics control request rejected".into());
    }
    decode(response).await
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let metadata = safe_metadata(path).ok()?;
    if !metadata.is_file() || !(1..=LIMIT as u64).contains(&metadata.len()) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= LIMIT).then_some(bytes)
}

fn owned_manifest(path: &Path, asset: &str) -> Option<(Vec<u8>, StoredLyrics)> {
    let bytes = read(path)?;
    let manifest: StoredLyrics = serde_json::from_slice(&bytes).ok()?;
    (manifest.asset_id == asset && manifest.provider == "lrclib").then_some((bytes, manifest))
}

fn save(path: &Path, bytes: &[u8], previous: Option<&[u8]>) -> Result<()> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err("invalid lyrics size".into());
    }
    let existing = read(path);
    if existing.as_deref() == Some(bytes) {
        return Ok(());
    }
    if existing.is_some() && existing.as_deref() != previous {
        return Err("unmanaged lyrics file".into());
    }
    let parent = path.parent().ok_or("lyrics path missing parent")?;
    if !safe_metadata(parent)?.is_dir() {
        return Err("invalid lyrics parent".into());
    }
    let mut part = tempfile::Builder::new()
        .suffix(".part")
        .tempfile_in(parent)?;
    part.write_all(bytes)?;
    part.as_file().sync_all()?;
    if existing.is_some() {
        if read(path) != existing {
            return Err("lyrics changed during write".into());
        }
        part.persist(path)?;
    } else {
        part.persist_noclobber(path)?;
    }
    Ok(())
}

fn ready(path: &Path, manifest: &StoredLyrics) -> Result<Value> {
    let metadata = safe_metadata(path)?;
    if !metadata.is_file() || !(1..=LIMIT as u64).contains(&metadata.len()) {
        return Err("invalid lyrics object".into());
    }
    let (digest, size) = hash_file(&mut File::open(path)?)?;
    Ok(json!({
        "status":"ready","digest":digest,"size_bytes":size,"format":manifest.format_name()
    }))
}

fn restore_text_sidecar(path: &Path, manifest: &StoredLyrics, previous: Option<&StoredLyrics>) {
    if let Some((extension, text)) = manifest.original_text() {
        let old = previous
            .and_then(StoredLyrics::original_text)
            .filter(|(old_extension, _)| *old_extension == extension);
        let _ = save(
            &path.with_extension(extension),
            text.as_bytes(),
            old.as_ref().map(|(_, text)| text.as_bytes()),
        );
    }
}

fn persist_manifest(
    path: &Path,
    manifest: &StoredLyrics,
    previous: Option<&(Vec<u8>, StoredLyrics)>,
) -> Result<()> {
    let bytes = serde_json::to_vec(manifest)?;
    save(path, &bytes, previous.map(|(bytes, _)| bytes.as_slice()))?;
    restore_text_sidecar(path, manifest, previous.map(|(_, manifest)| manifest));
    Ok(())
}

impl Storage {
    pub(super) async fn lyrics_object_path(&self, asset: &str, digest: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(asset)?;
        if id.to_string() != asset || !valid_digest(digest) {
            return Err("invalid lyrics identity".into());
        }
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM staged_objects
             WHERE kind='audio' AND digest=? AND state='verified_bytes')",
        )
        .bind(digest)
        .fetch_one(&self.database)
        .await?;
        if !exists {
            return Err("audio object unavailable".into());
        }
        let audio = self.object_path("audio", digest).await?;
        if !safe_metadata(&audio)?.is_file() {
            return Err("audio object unavailable".into());
        }
        Ok(audio.with_extension(format!("meowwave-{id}.lyrics.json")))
    }

    pub(super) async fn lyrics_step(
        &self,
        client: &Client,
        credentials: &Credentials,
        service: &LyricsService,
        source_policy: Option<&SourceSnapshot>,
    ) -> Result<()> {
        let Ok(_lyrics) = self.lyrics_slot.try_acquire() else {
            return Ok(());
        };
        let reply: Reply = post(
            client,
            credentials,
            "next",
            &json!({
                "generation":credentials.generation
            }),
        )
        .await?;
        let Some(target) = reply.target else {
            return Ok(());
        };
        let mut outcome = self
            .acquire_lyrics(service, &target, source_policy)
            .await
            .unwrap_or_else(|_| json!({"status":"retry"}));
        outcome["generation"] = json!(credentials.generation);
        outcome["asset_id"] = json!(target.asset_id);
        outcome["audio_digest"] = json!(target.audio_digest);
        outcome["query"] = json!(target.query);
        let _: Value = post(client, credentials, "complete", &outcome).await?;
        Ok(())
    }

    async fn acquire_lyrics(
        &self,
        service: &LyricsService,
        target: &Target,
        source_policy: Option<&SourceSnapshot>,
    ) -> Result<Value> {
        if target.query.len() > 4096 || Uuid::parse_str(&target.recording_id).is_err() {
            return Err("invalid lyrics target".into());
        }
        let query: LyricsQuery = serde_json::from_str(&target.query)?;
        let path = self
            .lyrics_object_path(&target.asset_id, &target.audio_digest)
            .await?;
        let previous = owned_manifest(&path, &target.asset_id);
        let usable = previous
            .as_ref()
            .map(|(_, manifest)| manifest)
            .filter(|manifest| {
                manifest.recording_id == target.recording_id
                    && manifest.query == query
                    && LrclibAdapter::decode_original(&query, &manifest.original).is_ok()
            });
        if let Some(manifest) = usable.filter(|manifest| {
            manifest.format == LyricsFormat::Lrc
                || now().saturating_sub(manifest.checked_at) < MONTH_MS
        }) {
            let _writer = self.lyrics_writer().await?;
            let path = self
                .lyrics_object_path(&target.asset_id, &target.audio_digest)
                .await?;
            restore_text_sidecar(&path, manifest, Some(manifest));
            return ready(&path, manifest);
        }
        if service.network_check(source_policy).is_err() {
            return usable.map_or_else(
                || Ok(json!({"status":"retry"})),
                |manifest| ready(&path, manifest),
            );
        }
        if fs2::available_space(&self.root)? < self.reserve.saturating_add(2 * LIMIT as u64) {
            return Err("insufficient space for lyrics".into());
        }
        let resolved = match service.resolve(&query, source_policy).await {
            Ok(resolved) => resolved,
            Err(error) => {
                if let Some(manifest) = usable {
                    return ready(&path, manifest);
                }
                return Ok(json!({"status":if error == LyricsError::LyricsNotFound {
                    "missing"
                } else {
                    "retry"
                }}));
            }
        };
        let manifest = StoredLyrics {
            recording_id: target.recording_id.clone(),
            asset_id: target.asset_id.clone(),
            provider: "lrclib".into(),
            metadata: resolved.scoped_metadata(
                "lrclib",
                &target.recording_id,
                Some(&target.asset_id),
                query.duration_ms,
            ),
            query,
            format: resolved.text.format,
            original: resolved.original,
            checked_at: now(),
        };
        // Do not hold the object writer while waiting for the lyrics provider.
        // Recheck the audio after obtaining it, in case deletion ran meanwhile.
        let _writer = self.lyrics_writer().await?;
        let path = self
            .lyrics_object_path(&target.asset_id, &target.audio_digest)
            .await?;
        persist_manifest(&path, &manifest, previous.as_ref())?;
        ready(&path, &manifest)
    }

    async fn lyrics_writer(&self) -> Result<tokio::sync::SemaphorePermit<'_>> {
        Ok(
            tokio::time::timeout(std::time::Duration::from_secs(2), self.write_slot.acquire())
                .await??,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn sidecar_save_never_overwrites_manual_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("song.lyrics.json");
        fs::write(&path, b"manual").unwrap();
        assert!(save(&path, b"new", None).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"manual");
        assert!(save(&path, b"new", Some(b"manual")).is_ok());
    }
}
