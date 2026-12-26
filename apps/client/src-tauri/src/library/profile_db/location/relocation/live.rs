//! Prepare a durable copy with the old profile inactive but still authoritative.
//! Confirmation commits the pointer while the progress dialog remains visible.
use super::*;
use crate::{auth::AuthClient, library::local_audio::directory::DirectoryProgress};

pub(super) fn mark_failed(root: &Path, value: &mut Move, error: AudioError) {
    value.phase = if restore_in_place(root, value).is_ok() {
        Phase::Failed
    } else {
        Phase::Prepared
    };
    value.error = Some(error_code(error));
    let target = destination(root, value);
    value.cleanup_pending = staging(&target, value)
        .and_then(|path| exists(&path))
        .unwrap_or(true)
        || (!value.in_place && value.stage_digest.is_some() && exists(&target).unwrap_or(true));
    let _ = save(root, value);
}

pub(crate) async fn prepare_live(
    root: PathBuf,
    id: Uuid,
    progress: tauri::ipc::Channel<DirectoryProgress>,
) -> Result<(), AudioError> {
    tauri::async_runtime::spawn_blocking(move || {
        tauri::async_runtime::block_on(async {
            let mut value = read_move(&root, id)?.ok_or(ERROR)?;
            if value.phase != Phase::Pending || !value.live_prepare {
                return Err(AudioError::DownloadBusy);
            }
            let result = prepare::prepare_with_progress(&root, &mut value, |event| {
                let _ = progress.send(event);
            })
            .await;
            if let Err(error) = result {
                mark_failed(&root, &mut value, error);
            }
            result
        })
    })
    .await
    .map_err(|_| ERROR)?
}

pub(crate) async fn commit_live(auth: &AuthClient) -> Result<(), AudioError> {
    // Do not open the original SQLite database again after a verified copy.
    let id = {
        let session = auth.lock_session().await;
        let session = session
            .as_ref()
            .filter(|s| s.can_read_offline())
            .ok_or(ERROR)?;
        crate::library::profile_db::profile_key(&session.origin, session.user.id)
    };
    let root = auth.data_root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        tauri::async_runtime::block_on(async {
            let mut value = read_move(&root, id)?.ok_or(ERROR)?;
            if value.phase != Phase::Prepared || !value.live_prepare {
                return Err(AudioError::DownloadBusy);
            }
            // The user has now explicitly authorized cutover. A crash from
            // this point may recover the verified stage on the next launch.
            value.live_prepare = false;
            save(&root, &value)?;
            let result = commit(&root, &mut value).await;
            if read_location(&root, id).ok().flatten().as_ref() == Some(&value.target) {
                value.phase = Phase::Done;
                value.cleanup_pending = true;
                value.error = None;
                let _ = save(&root, &value);
                return Ok(());
            }
            if let Err(error) = result {
                mark_failed(&root, &mut value, error);
            }
            result
        })
    })
    .await
    .map_err(|_| ERROR)?
}

pub(super) async fn cancel_prepared(root: &Path, mut value: Move) -> Result<(), AudioError> {
    let root = root.to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let target = destination(&root, &value);
        let stage = staging(&target, &value)?;
        let cleaned = if !exists(&stage)? {
            true
        } else if validate_marked(&stage, &value.target).is_ok() {
            tree::scan(&stage, false).is_ok_and(|tree| {
                value.stage_digest.as_ref() == Some(&tree.digest()) && !tree.cleanup(&stage)
            })
        } else {
            false
        };
        // Never delete an unverified stage or anything from the source.
        value.phase = Phase::Failed;
        value.live_prepare = false;
        value.error = None;
        value.cleanup_pending = !cleaned;
        save(&root, &value)
    })
    .await
    .map_err(|_| ERROR)?
}

pub(crate) fn abort_live(root: &Path, id: Uuid, error: AudioError) {
    if let Ok(Some(mut value)) = read_move(root, id) {
        if value.live_prepare && value.phase == Phase::Pending {
            mark_failed(root, &mut value, error);
        }
    }
}

/// Cleanup is intentionally a post-start background operation. It verifies
/// the original tree again and will not touch an unknown or changed copy.
pub(crate) fn cleanup_committed(root: &Path) {
    let Ok(entries) = fs::read_dir(registry(root)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|s| s.strip_suffix(".move.json"))
            .and_then(|key| Uuid::parse_str(key).ok())
        else {
            continue;
        };
        let Ok(Some(mut value)) = read_move(root, id) else {
            continue;
        };
        if value.phase == Phase::Done
            && value.cleanup_pending
            && read_location(root, id).ok().flatten().as_ref() == Some(&value.target)
        {
            let _ = finish_cleanup(root, &mut value);
        }
    }
}
