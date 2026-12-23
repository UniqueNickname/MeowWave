use sqlx::{Connection, QueryBuilder, Sqlite, SqliteConnection};
use std::os::windows::fs::MetadataExt;

use super::*;
use crate::library::{
    local_profile::{hold_profile_scope, profile_scope},
    profile_db, AuthClient,
};

mod display;

const PREVIEW_LIMIT: i64 = 40;
const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

pub(crate) struct Inventory {
    pub(crate) revision: String,
    pub(crate) registry: Option<Vec<(ManagedAudio, DownloadDisplay)>>,
    pub(crate) unavailable_ids: Option<Vec<String>>,
    pub(crate) preview_total: Option<i64>,
}

pub(crate) async fn revision(db: &mut SqliteConnection) -> Result<String, AudioError> {
    sqlx::query_scalar("SELECT token FROM download_inventory_stamp WHERE singleton=1")
        .fetch_one(db)
        .await
        .map_err(|_| ERROR)
}

pub(crate) async fn assets(
    db: &mut SqliteConnection,
    limit: i64,
) -> Result<Vec<ManagedAudio>, AudioError> {
    sqlx::query_as(
        "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, provenance, legacy_source_provider, audio_quality, declared_import_origin
         FROM managed_audio ORDER BY saved_at DESC, recording_id LIMIT ?",
    )
    .bind(limit)
    .fetch_all(db)
    .await
    .map_err(|_| ERROR)
}

const PRIORITY_LIMIT: usize = 64;

async fn priority_assets(
    db: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<ManagedAudio>, AudioError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path, provenance, legacy_source_provider, audio_quality, declared_import_origin
         FROM managed_audio WHERE recording_id IN (",
    );
    let mut binds = query.separated(", ");
    for id in ids.iter().take(PRIORITY_LIMIT) {
        binds.push_bind(id.to_string());
    }
    binds.push_unseparated(") ORDER BY recording_id");
    query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|_| ERROR)
}

pub(crate) async fn read_priority(
    auth: &AuthClient,
    ids: &[Uuid],
) -> Result<Inventory, AudioError> {
    if ids.len() > PRIORITY_LIMIT {
        return Err(ERROR);
    }
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let mut db = profile_db::open_database(&scope.path)
        .await
        .map_err(|_| ERROR)?;
    let mut tx = db.begin().await.map_err(|_| ERROR)?;
    let token = revision(&mut tx).await?;
    let (root, legacy) = super::super::directory::read_root(&mut tx, &scope.path).await?;
    let directory = super::super::directory::managed_path(&scope.path, root.as_deref(), legacy)?;
    let rows = priority_assets(&mut tx, ids).await?;
    tx.commit().await.map_err(|_| ERROR)?;
    // Filesystem checks run without a database transaction or a profile lease.
    let checked_directory = directory.clone();
    let (mut rows, present_ids) = tauri::async_runtime::spawn_blocking(move || {
        let present_ids = rows
            .iter()
            .filter(|asset| present(&checked_directory, asset))
            .map(|asset| asset.recording_id.clone())
            .collect::<std::collections::HashSet<_>>();
        (rows, present_ids)
    })
    .await
    .map_err(|_| ERROR)?;
    let mut tx = db.begin().await.map_err(|_| ERROR)?;
    let current = revision(&mut tx).await?;
    if current != token {
        // Writes to unrelated tracks or metadata must not starve a visible batch.
        // If any requested file or its root changed, retry with a new disk check.
        let (root, legacy) = super::super::directory::read_root(&mut tx, &scope.path).await?;
        if super::super::directory::managed_path(&scope.path, root.as_deref(), legacy)? != directory
            || priority_assets(&mut tx, ids).await? != rows
        {
            return Err(ERROR);
        }
    }
    rows.retain(|asset| present_ids.contains(&asset.recording_id));
    let rows = display::assemble(&mut tx, scope.device, rows, true).await?;
    tx.commit().await.map_err(|_| ERROR)?;
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    Ok(Inventory {
        revision: current,
        registry: Some(rows),
        unavailable_ids: None,
        preview_total: None,
    })
}

pub(super) fn present(directory: &Path, asset: &ManagedAudio) -> bool {
    let Ok(path) = asset_path(directory, &asset.extension, &asset.relative_path) else {
        return false;
    };
    let Ok(metadata) = fs::symlink_metadata(&path) else {
        return false;
    };
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || metadata.len() != asset.size_bytes as u64
    {
        return false;
    }
    // Commits verify the hash before storing the managed asset. Recheck the
    // digest off-thread if the file was modified after commit, or the
    // timestamp cannot be read. The audio-open path always verifies again.
    let changed = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .is_none_or(|time| time.as_secs() > asset.saved_at.max(0) as u64);
    !changed
        || digest(&path).is_ok_and(|(size, sum)| size == asset.size_bytes && sum == asset.sha256)
}

pub(crate) async fn read(
    auth: &AuthClient,
    known: Option<&str>,
    reconcile: bool,
    preview: bool,
) -> Result<Inventory, AudioError> {
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let mut db = profile_db::open_database(&scope.path)
        .await
        .map_err(|_| ERROR)?;
    // All registry and metadata reads see the same SQLite snapshot. The
    // session is verified before publication, never held while touching audio.
    let mut tx = db.begin().await.map_err(|_| ERROR)?;
    let directory = if reconcile {
        let (root, legacy) = super::super::directory::read_root(&mut tx, &scope.path).await?;
        Some(super::super::directory::managed_path(
            &scope.path,
            root.as_deref(),
            legacy,
        )?)
    } else {
        None
    };
    let token = revision(&mut tx).await?;
    let changed = known != Some(token.as_str());
    let list = if changed || reconcile {
        assets(
            &mut tx,
            if preview && !reconcile {
                PREVIEW_LIMIT
            } else {
                -1
            },
        )
        .await?
    } else {
        Vec::new()
    };
    let preview_total = if changed && preview && !reconcile {
        Some(
            sqlx::query_scalar("SELECT count(*) FROM managed_audio")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| ERROR)?,
        )
    } else {
        None
    };
    let (registry, to_check) = if reconcile {
        (None, list)
    } else if changed {
        let registry = display::assemble(&mut tx, scope.device, list, preview).await?;
        (Some(registry), Vec::new())
    } else {
        (None, Vec::new())
    };
    tx.commit().await.map_err(|_| ERROR)?;
    let unavailable_ids = if let Some(directory) = directory {
        Some(
            tauri::async_runtime::spawn_blocking(move || {
                to_check
                    .into_iter()
                    .filter_map(|asset| {
                        (!present(&directory, &asset)).then_some(asset.recording_id)
                    })
                    .collect()
            })
            .await
            .map_err(|_| ERROR)?,
        )
    } else {
        None
    };
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    // A registry snapshot can be one revision behind while downloads continue;
    // the next probe fetches the latest. Only a presence proof requires an unchanged stamp.
    if reconcile && revision(&mut db).await? != token {
        return Err(ERROR);
    }
    Ok(Inventory {
        revision: token,
        registry,
        unavailable_ids,
        preview_total,
    })
}

#[cfg(test)]
mod tests;
