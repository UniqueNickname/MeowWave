//! Fail-closed retention: only confirmed, continuously unprotected managed copies.
use std::{
    ffi::OsString,
    fs,
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

use super::{enqueue, managed::asset_path, AudioError, AuthClient, FileState, LocalAudioProfile};

mod quarantine;
mod removal;

pub(crate) use removal::remove_managed;

const RETENTION_MS: i64 = 14 * 24 * 60 * 60 * 1000;
const MAX_GAP_MS: i64 = 36 * 60 * 60 * 1000;
const CLOCK_TOLERANCE_MS: i64 = 5 * 60 * 1000;

#[derive(Deserialize)]
struct Evidence {
    revision: String,
    observed_at_ms: i64,
    items: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    recording_id: Uuid,
    protected: bool,
}

#[derive(sqlx::FromRow)]
struct Observation {
    revision: String,
    unprotected_since_ms: i64,
    observed_at_ms: i64,
    local_observed_at_ms: i64,
}

fn unprotected_since(
    previous: Option<&Observation>,
    revision: &str,
    server_now: i64,
    local_now: i64,
) -> i64 {
    previous
        .filter(|old| {
            let server_delta = server_now.saturating_sub(old.observed_at_ms);
            let local_delta = local_now.saturating_sub(old.local_observed_at_ms);
            old.revision == revision
                && old.unprotected_since_ms <= old.observed_at_ms
                && (0..=MAX_GAP_MS).contains(&server_delta)
                && (0..=MAX_GAP_MS).contains(&local_delta)
                && server_delta.abs_diff(local_delta) <= CLOCK_TOLERANCE_MS as u64
        })
        .map_or(server_now, |old| old.unprotected_since_ms)
}

fn storage_error(_: sqlx::Error) -> AudioError {
    AudioError::AudioLinkStorageUnavailable
}

fn local_now() -> Result<i64, AudioError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    i64::try_from(elapsed.as_millis()).map_err(|_| AudioError::AudioLinkStorageUnavailable)
}

async fn has_pending(database: &mut SqliteConnection) -> Result<bool, AudioError> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM outbox WHERE kind IN ('like', 'save_album') OR kind GLOB 'playlist*')
           OR EXISTS (SELECT 1 FROM external_playlist_intents WHERE state='pending')
           OR EXISTS (SELECT 1 FROM provider_observations WHERE like_op IS NOT NULL)",
    )
    .fetch_one(database)
    .await
    .map_err(storage_error)
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.file_attributes() & 0x400 == 0)
}

fn safe_directory(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_dir() && metadata.file_attributes() & 0x400 == 0)
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn windows_path(wide: &[u16]) -> PathBuf {
    PathBuf::from(OsString::from_wide(wide))
}

fn canonical_key(path: &Path) -> Option<String> {
    fs::canonicalize(path).ok().map(|path| path_key(&path))
}

fn matches_path(path: &Path, other: &Path) -> bool {
    path_key(path) == path_key(other)
        || canonical_key(path)
            .zip(canonical_key(other))
            .is_some_and(|(left, right)| left == right)
}

async fn manual_paths(database: &mut SqliteConnection) -> Result<Vec<PathBuf>, AudioError> {
    let paths: Vec<Vec<u8>> = sqlx::query_scalar("SELECT windows_path FROM local_audio_links")
        .fetch_all(database)
        .await
        .map_err(storage_error)?;
    Ok(paths
        .into_iter()
        .map(|bytes| {
            let wide: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            windows_path(&wide)
        })
        .collect())
}

pub(crate) async fn sweep(
    auth: &AuthClient,
    loaded_path: Option<&[u16]>,
) -> Result<(), AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let directory = profile.managed_directory()?;
    if !safe_directory(&directory) {
        return Ok(());
    }
    quarantine::recover(&mut profile.database, &directory).await?;
    if !auth.wake.cleanup_allowed()
        || !super::auto_download::cleanup_enabled(&mut profile.database, profile.device).await?
    {
        return Ok(());
    }
    if has_pending(&mut profile.database).await? {
        sqlx::query("DELETE FROM managed_retention")
            .execute(&mut profile.database)
            .await
            .map_err(storage_error)?;
        return Ok(());
    }
    let after: String =
        sqlx::query_scalar("SELECT after_recording FROM managed_maintenance WHERE singleton = 1")
            .fetch_one(&mut profile.database)
            .await
            .map_err(storage_error)?;
    let mut rows = batch(&mut profile.database, &after).await?;
    if rows.is_empty() && !after.is_empty() {
        rows = batch(&mut profile.database, "").await?;
    }
    if rows.is_empty() {
        return Ok(());
    }
    let ids = rows
        .iter()
        .map(|(recording, _, _, _)| Uuid::parse_str(recording))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let query = ids
        .iter()
        .map(Uuid::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let evidence: Evidence = profile
        ._session
        .as_mut()
        .ok_or(AudioError::AudioProfileUnavailable)?
        .request_json(auth, "v1/me/storage/protection", 64 * 1024, |mut url| {
            url.query_pairs_mut().append_pair("recording_ids", &query);
            auth.http.get(url)
        })
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    if evidence.revision.is_empty()
        || evidence.revision.len() > 128
        || evidence.observed_at_ms <= 0
        || evidence.items.len() != ids.len()
        || evidence
            .items
            .iter()
            .zip(&ids)
            .any(|(entry, id)| entry.recording_id != *id)
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let local_now = local_now()?;
    let loaded = loaded_path.map(windows_path);
    for ((recording, asset, extension, relative), entry) in rows.iter().zip(&evidence.items) {
        let asset_id =
            Uuid::parse_str(asset).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        let mut transaction = profile
            .database
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(storage_error)?;
        // Recheck under the same write lock as retirement: a settings change
        // during the protection request must prevent a new deletion.
        if !auth.wake.cleanup_allowed()
            || !super::auto_download::cleanup_enabled(&mut transaction, profile.device).await?
        {
            return Ok(());
        }
        if has_pending(&mut transaction).await? {
            sqlx::query("DELETE FROM managed_retention")
                .execute(&mut *transaction)
                .await
                .map_err(storage_error)?;
            transaction.commit().await.map_err(storage_error)?;
            return Ok(());
        }
        if entry.protected {
            sqlx::query("DELETE FROM managed_retention WHERE recording_id = ?")
                .bind(recording)
                .execute(&mut *transaction)
                .await
                .map_err(storage_error)?;
            transaction.commit().await.map_err(storage_error)?;
            continue;
        }
        let previous: Option<Observation> = sqlx::query_as(
            "SELECT revision, unprotected_since_ms, observed_at_ms, local_observed_at_ms
             FROM managed_retention WHERE recording_id = ?",
        )
        .bind(recording)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(storage_error)?;
        let since = unprotected_since(
            previous.as_ref(),
            &evidence.revision,
            evidence.observed_at_ms,
            local_now,
        );
        sqlx::query(
            "INSERT INTO managed_retention VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(recording_id) DO UPDATE SET revision=excluded.revision,
             unprotected_since_ms=excluded.unprotected_since_ms,
             observed_at_ms=excluded.observed_at_ms,
             local_observed_at_ms=excluded.local_observed_at_ms",
        )
        .bind(recording)
        .bind(&evidence.revision)
        .bind(since)
        .bind(evidence.observed_at_ms)
        .bind(local_now)
        .execute(&mut *transaction)
        .await
        .map_err(storage_error)?;
        let due = evidence.observed_at_ms.saturating_sub(since) >= RETENTION_MS;
        let path = asset_path(&directory, extension, relative)?;
        let mut retired = None;
        if due && regular_file(&path) {
            let manually_linked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM local_audio_links WHERE recording_id = ?)",
            )
            .bind(recording)
            .fetch_one(&mut *transaction)
            .await
            .map_err(storage_error)?;
            let manual = manual_paths(&mut transaction).await?;
            let held = loaded
                .as_ref()
                .is_some_and(|other| canonical_key(other).is_none() || matches_path(&path, other));
            if !auth.wake.cleanup_allowed() {
                return Ok(());
            }
            if !manually_linked && !held && !manual.iter().any(|other| matches_path(&path, other)) {
                if let Some(tombstone) = auth
                    .wake
                    .allow_retirement(|| quarantine::retire(&directory, &path, asset_id))
                    .flatten()
                {
                    let deleted = sqlx::query(
                        "DELETE FROM managed_audio WHERE recording_id = ? AND asset_id = ?",
                    )
                    .bind(recording)
                    .bind(asset)
                    .execute(&mut *transaction)
                    .await
                    .map_err(storage_error)?;
                    if deleted.rows_affected() != 1 {
                        return Err(AudioError::AudioLinkStorageUnavailable);
                    }
                    enqueue(
                        &mut transaction,
                        profile.device,
                        entry.recording_id,
                        FileState::Removed,
                    )
                    .await
                    .map_err(storage_error)?;
                    retired = Some(tombstone);
                }
            }
        }
        // If SQL or commit fails after rename, the next recovery restores the
        // original while its row still exists. Never unlink before commit.
        transaction.commit().await.map_err(storage_error)?;
        if let Some(path) = retired {
            let _ = fs::remove_file(path);
        }
    }
    if let Some((last, _, _, _)) = rows.last() {
        sqlx::query("UPDATE managed_maintenance SET after_recording = ? WHERE singleton = 1")
            .bind(last)
            .execute(&mut profile.database)
            .await
            .map_err(storage_error)?;
    }
    Ok(())
}

type ManagedRow = (String, String, String, String);

async fn batch(
    database: &mut SqliteConnection,
    after: &str,
) -> Result<Vec<ManagedRow>, AudioError> {
    sqlx::query_as(
        "SELECT recording_id, asset_id, extension, relative_path FROM managed_audio
         WHERE recording_id > ? ORDER BY recording_id LIMIT 100",
    )
    .bind(after)
    .fetch_all(database)
    .await
    .map_err(storage_error)
}

pub(super) use quarantine::restore_if_needed;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_requires_continuous_evidence_and_a_reliable_clock() {
        let old = Observation {
            revision: "epoch/1/2".into(),
            unprotected_since_ms: 1_000,
            observed_at_ms: RETENTION_MS - 3_600_000,
            local_observed_at_ms: RETENTION_MS - 3_600_000,
        };
        let now = RETENTION_MS + 1_000;
        assert_eq!(unprotected_since(Some(&old), "epoch/1/2", now, now), 1_000);
        assert_eq!(now - 1_000, RETENTION_MS);
        assert_eq!(unprotected_since(Some(&old), "epoch/2/2", now, now), now);
        assert_eq!(unprotected_since(Some(&old), "epoch/1/2", now, 100), now);
        let later = now + MAX_GAP_MS;
        assert_eq!(
            unprotected_since(Some(&old), "epoch/1/2", later, later),
            later
        );
    }
}
