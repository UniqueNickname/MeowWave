//! Durable restart-only relocation. The current process never changes its own
//! database location. A new process handles the journal before opening profiles.
mod database;
mod requests;
#[cfg(test)]
mod tests;
pub(crate) use requests::{cancel, may_restart, request};
mod tree;

use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Pending,
    Prepared,
    Done,
    Failed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Move {
    version: u8,
    profile: Uuid,
    old: Option<Location>,
    target: Location,
    phase: Phase,
    #[serde(default)]
    in_place: bool,
    media: Option<PathBuf>,
    profile_digest: Option<String>,
    media_digest: Option<String>,
    stage_digest: Option<String>,
    error: Option<String>,
    cleanup_pending: bool,
}

#[derive(Default)]
pub(crate) struct Status {
    pub(crate) pending: bool,
    pub(crate) target: Option<String>,
    pub(crate) error: Option<String>,
    pub(crate) cleanup_pending: bool,
}

fn profile_of(path: &Path) -> Result<Uuid, AudioError> {
    path.parent()
        .and_then(Path::file_name)
        .and_then(|part| part.to_str())
        .and_then(|part| Uuid::parse_str(part).ok())
        .ok_or(ERROR)
}

fn read_move(root: &Path, id: Uuid) -> Result<Option<Move>, AudioError> {
    let value: Option<Move> = read_json(&journal_path(root, id))?;
    if let Some(value) = &value {
        if value.version != 1
            || value.profile != id
            || value.target.profile != id
            || value.target.version != 1
            || value
                .old
                .as_ref()
                .is_some_and(|old| old.profile != id || old.version != 1)
        {
            return Err(ERROR);
        }
    }
    Ok(value)
}

fn save(root: &Path, value: &Move) -> Result<(), AudioError> {
    write_json(&journal_path(root, value.profile), value)
}

pub(crate) fn status(root: &Path, path: &Path) -> Result<Status, AudioError> {
    let id = profile_of(path)?;
    let Some(value) = read_move(root, id)? else {
        return Ok(Status::default());
    };
    let pending = matches!(value.phase, Phase::Pending | Phase::Prepared);
    let target = (pending || value.phase == Phase::Failed).then(|| {
        directory_path(root, id, value.target.base.as_deref())
            .to_string_lossy()
            .into_owned()
    });
    Ok(Status {
        pending,
        target,
        error: value.error,
        cleanup_pending: value.cleanup_pending,
    })
}

fn error_code(error: AudioError) -> String {
    match error {
        AudioError::DownloadDirectoryInvalid => "DOWNLOAD_DIRECTORY_INVALID",
        AudioError::DownloadDirectoryNotEmpty => "DOWNLOAD_DIRECTORY_NOT_EMPTY",
        AudioError::DownloadBusy => "DOWNLOAD_BUSY",
        _ => "DIRECTORY_MIGRATION_FAILED",
    }
    .into()
}

fn exists(path: &Path) -> Result<bool, AudioError> {
    path.try_exists().map_err(|_| ERROR)
}

fn overlap(a: &Path, b: &Path) -> Result<bool, AudioError> {
    let a = database::path_key(a)?;
    let b = database::path_key(b)?;
    Ok(a.starts_with(&b) || b.starts_with(&a))
}

fn validate_trees(
    profile: &Path,
    media: Option<&Path>,
    target: &Path,
    in_place: bool,
) -> Result<(), AudioError> {
    if (!in_place && overlap(profile, target)?)
        || media.is_some_and(|media| {
            overlap(media, profile).unwrap_or(true) || overlap(media, target).unwrap_or(true)
        })
    {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    Ok(())
}

fn original_path(root: &Path, value: &Move) -> PathBuf {
    directory_path(
        root,
        value.profile,
        value.old.as_ref().and_then(|old| old.base.as_deref()),
    )
}

fn backup(root: &Path, value: &Move) -> Result<PathBuf, AudioError> {
    let original = original_path(root, value);
    Ok(original.parent().ok_or(ERROR)?.join(format!(
        ".meowwave-profile-backup-{}",
        value.target.movement
    )))
}

fn source_path(root: &Path, value: &Move) -> Result<PathBuf, AudioError> {
    let backup = backup(root, value)?;
    if value.in_place && exists(&backup)? {
        Ok(backup)
    } else {
        Ok(original_path(root, value))
    }
}

pub(super) fn requires_recovery(
    root: &Path,
    id: Uuid,
    current: Option<&Location>,
) -> Result<bool, AudioError> {
    let Some(value) = read_move(root, id)? else {
        return Ok(false);
    };
    Ok(value.in_place
        && current != Some(&value.target)
        && matches!(
            value.phase,
            Phase::Pending | Phase::Prepared | Phase::Failed
        )
        && exists(&backup(root, &value)?)?)
}

fn destination(root: &Path, value: &Move) -> PathBuf {
    directory_path(root, value.profile, value.target.base.as_deref())
}

fn staging(target: &Path, value: &Move) -> Result<PathBuf, AudioError> {
    let parent = target.parent().ok_or(ERROR)?;
    Ok(parent.join(format!(".meowwave-profile-move-{}", value.target.movement)))
}

async fn prepare(root: &Path, value: &mut Move) -> Result<(), AudioError> {
    let source = original_path(root, value);
    let target = destination(root, value);
    if let Some(base) = &value.target.base {
        directory::local_root(base.to_str().ok_or(ERROR)?)?;
    }
    if !value.in_place && exists(&target)? {
        return Err(AudioError::DownloadDirectoryNotEmpty);
    }
    if let Some(old) = &value.old {
        validate_marked(&source, old)?;
    }
    let media = database::source(&source.join("sync.sqlite"), &target).await?;
    validate_trees(&source, media.as_deref(), &target, value.in_place)?;
    let stage = staging(&target, value)?;
    layout::ensure_directory(stage.parent().ok_or(ERROR)?)?;
    let profile_tree = tree::scan(&source, false)?;
    let media_tree = media
        .as_ref()
        .map(|path| tree::scan(path, true))
        .transpose()?;
    let required = profile_tree
        .byte_count()?
        .checked_add(media_tree.as_ref().map_or(Ok(0), tree::Tree::byte_count)?)
        .ok_or(ERROR)?;
    if !exists(&stage)?
        && crate::library::local_audio::auto_download::free_bytes(stage.parent().ok_or(ERROR)?)
            .is_none_or(|free| free < required)
    {
        return Err(ERROR);
    }
    // A previous interruption can leave an incomplete stage. Do not remove
    // or overwrite an unknown file; resume only exact copies or absent files.
    if !exists(&stage)? {
        fs::create_dir(&stage).map_err(|_| ERROR)?;
        write_marker(&stage, &value.target)?;
    } else {
        let marker: Option<Location> = read_json(&stage.join(MARKER))?;
        if marker.as_ref() != Some(&value.target) {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
    }
    let partial = stage.join(format!(".meowwave-partial-{}", value.target.movement));
    if fs::symlink_metadata(&partial).is_ok() {
        let metadata = fs::symlink_metadata(&partial).map_err(|_| ERROR)?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err(ERROR);
        }
        fs::remove_file(&partial).map_err(|_| ERROR)?;
    }
    let total = profile_tree.file_count() + media_tree.as_ref().map_or(0, tree::Tree::file_count);
    let mut done = 0usize;
    let mut progress = || {
        done += 1;
        if done == total || done.is_multiple_of(250) {
            eprintln!("meowwave: profile migration copied {done}/{total} files");
        }
    };
    // A stale default managed tree can coexist with a custom audio root.
    // Preserve it separately, without competing with active relative paths.
    let legacy_name = format!("legacy-managed-audio-{}", value.target.movement);
    let profile_map = |path: &Path| {
        if path == Path::new(MARKER) {
            return None;
        }
        if media.is_some() && path.starts_with("managed-audio") {
            return Some(
                PathBuf::from(&legacy_name).join(path.strip_prefix("managed-audio").ok()?),
            );
        }
        Some(path.to_owned())
    };
    let media_map = |path: &Path| Some(PathBuf::from("managed-audio").join(path));
    let mut shape = tree::Shape::default();
    shape.include(&profile_tree, profile_map)?;
    if let Some(tree) = &media_tree {
        shape.include(tree, media_map)?;
    }
    shape.files.insert(PathBuf::from(MARKER));
    shape.dirs.insert(PathBuf::from("managed-audio"));
    profile_tree.copy(&source, &stage, &partial, profile_map, &mut progress)?;
    if let (Some(media), Some(tree)) = (&media, &media_tree) {
        tree.copy(media, &stage, &partial, media_map, &mut progress)?;
    }
    layout::ensure_directory(&stage.join("managed-audio"))?;
    shape.verify(&tree::scan(&stage, false)?)?;
    database::prepare_target(&stage.join("sync.sqlite")).await?;
    validate_marked(&stage, &value.target)?;
    // Capture original digests for safe recovery/cleanup and immutable staged
    // digest for a crash after the directory rename, before pointer commit.
    value.profile_digest = Some(profile_tree.digest());
    value.media_digest = media_tree.map(|tree| tree.digest());
    value.stage_digest = Some(tree::scan(&stage, false)?.digest());
    value.media = media;
    value.phase = Phase::Prepared;
    save(root, value)
}

fn finish_cleanup(root: &Path, value: &mut Move) -> Result<(), AudioError> {
    let old = if value.in_place {
        backup(root, value)?
    } else {
        original_path(root, value)
    };
    // Re-scan before deleting anything. If a previous cleanup was interrupted
    // or a user has changed the old copy, retain it and report a warning.
    if !exists(&old)? && value.media.as_ref().map(|path| exists(path)).transpose()? != Some(true) {
        value.cleanup_pending = false;
        value.phase = Phase::Done;
        value.error = None;
        return save(root, value);
    }
    let profile = tree::scan(&old, true);
    let media = value
        .media
        .as_ref()
        .map(|path| tree::scan(path, true))
        .transpose();
    let pending = match (profile, media) {
        (Ok(profile), Ok(media))
            if value.profile_digest.as_ref() == Some(&profile.digest())
                && value.media_digest == media.as_ref().map(tree::Tree::digest) =>
        {
            let mut pending = profile.cleanup(&old);
            if let (Some(path), Some(tree)) = (&value.media, &media) {
                pending |= tree.cleanup(path);
            }
            pending
        }
        _ => true,
    };
    value.cleanup_pending = pending;
    value.phase = Phase::Done;
    value.error = None;
    save(root, value)
}

async fn execute(root: &Path, value: &mut Move) -> Result<(), AudioError> {
    let current = read_location(root, value.profile)?;
    let target = destination(root, value);
    if current.as_ref() == Some(&value.target) {
        // Crash after pointer commit: the target has ownership even if the
        // journal still says prepared. Never roll back to stale source data.
        validate_marked(&target, &value.target)?;
        return finish_cleanup(root, value);
    }
    if current != value.old {
        return Err(ERROR);
    }
    if value.phase == Phase::Pending {
        prepare(root, value).await?;
    }
    if value.phase != Phase::Prepared {
        return Err(ERROR);
    }
    let source = source_path(root, value)?;
    if let Some(old) = &value.old {
        validate_marked(&source, old)?;
    }
    validate_trees(&source, value.media.as_deref(), &target, value.in_place)?;
    // A crash/reopen may have left a fully staged or published target. Never
    // commit it if the authoritative source has since changed.
    if value.profile_digest.as_ref() != Some(&tree::scan(&source, false)?.digest())
        || value.media_digest
            != value
                .media
                .as_ref()
                .map(|path| tree::scan(path, true).map(|t| t.digest()))
                .transpose()?
    {
        return Err(ERROR);
    }
    let stage = staging(&target, value)?;
    let already_replaced = value.in_place && exists(&backup(root, value)?)?;
    let prepared = if exists(&target)? && (!value.in_place || already_replaced) {
        &target
    } else {
        &stage
    };
    validate_marked(prepared, &value.target)?;
    if value.stage_digest.as_ref() != Some(&tree::scan(prepared, false)?.digest()) {
        return Err(ERROR);
    }
    if prepared == &stage {
        layout::check_parents(target.parent().ok_or(ERROR)?)?;
        if value.in_place && !already_replaced {
            let backup = backup(root, value)?;
            if exists(&backup)? {
                return Err(AudioError::DownloadDirectoryNotEmpty);
            }
            fs::rename(&target, &backup).map_err(|_| ERROR)?;
        }
        if exists(&target)? {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
        fs::rename(&stage, &target).map_err(|_| ERROR)?;
    }
    // **Commit point**. Before it the source remains authoritative; after it
    // recovery must follow the verified destination, even if cleanup fails.
    write_json(&pointer_path(root, value.profile), &value.target)?;
    finish_cleanup(root, value)
}

fn restore_in_place(root: &Path, value: &Move) -> Result<(), AudioError> {
    if !value.in_place {
        return Ok(());
    }
    let backup = backup(root, value)?;
    if !exists(&backup)? {
        return Ok(());
    }
    if let Some(old) = &value.old {
        validate_marked(&backup, old)?;
    }
    if value.profile_digest.as_ref() != Some(&tree::scan(&backup, false)?.digest()) {
        return Err(ERROR);
    }
    let target = destination(root, value);
    let stage = staging(&target, value)?;
    if exists(&target)? {
        validate_marked(&target, &value.target)?;
        if exists(&stage)? {
            return Err(ERROR);
        }
        fs::rename(&target, &stage).map_err(|_| ERROR)?;
    }
    fs::rename(&backup, &target).map_err(|_| ERROR)
}

pub(crate) async fn run_pending(root: &Path) {
    let Ok(entries) = fs::read_dir(registry(root)) else {
        return;
    };
    let ids: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            name.to_str()?
                .strip_suffix(".move.json")
                .and_then(|key| Uuid::parse_str(key).ok())
        })
        .collect();
    for id in ids {
        let Ok(Some(mut value)) = read_move(root, id) else {
            continue;
        };
        if !matches!(value.phase, Phase::Pending | Phase::Prepared) {
            continue;
        }
        if let Err(error) = execute(root, &mut value).await {
            // A failed cleanup/status write must never undo a committed pointer.
            if read_location(root, id).ok().flatten().as_ref() == Some(&value.target) {
                value.phase = Phase::Done;
                value.cleanup_pending = true;
            } else {
                value.phase = if restore_in_place(root, &value).is_ok() {
                    Phase::Failed
                } else {
                    Phase::Prepared
                };
                value.error = Some(error_code(error));
                let target = destination(root, &value);
                let stage_left = staging(&target, &value)
                    .and_then(|path| exists(&path))
                    .unwrap_or(true);
                // Failed/unverified copies cannot be deleted automatically.
                // Keep a visible cleanup warning instead of hiding leftovers.
                let published_left = !value.in_place
                    && value.phase == Phase::Failed
                    && value.stage_digest.is_some()
                    && exists(&target).unwrap_or(true);
                value.cleanup_pending = stage_left || published_left;
                if value.cleanup_pending {
                    eprintln!("meowwave: incomplete profile migration; original remains authoritative; staging: {}", staging(&target, &value).unwrap_or(target).display());
                }
            }
            let _ = save(root, &value);
        }
    }
}
