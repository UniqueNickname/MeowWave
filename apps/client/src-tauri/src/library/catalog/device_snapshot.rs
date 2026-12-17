use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use meowwave_native_music::catalog_snapshot::{Snapshot, SnapshotError};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use uuid::Uuid;

use super::{AuthClient, AuthError};

mod pages;
pub(super) use pages::{page, CURSOR_PREFIX};

const CONFIG: &str = "offline-catalog.json";
const MAX_CONFIG_BYTES: u64 = 128 * 1024;

#[derive(Clone, Deserialize, Serialize)]
struct Selected {
    path: PathBuf,
    id: String,
    revision: Uuid,
}

#[derive(Default, Deserialize, Serialize)]
struct Config {
    current: Option<Selected>,
    previous: Option<Selected>,
}

#[derive(Serialize)]
pub(crate) struct Status {
    state: &'static str,
    path: Option<PathBuf>,
    version: Option<u32>,
    bytes: Option<u64>,
    generation: Option<String>,
    can_restore: bool,
}

impl Config {
    fn read(root: &Path) -> Result<Self, AuthError> {
        let file = match std::fs::File::open(root.join(CONFIG)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(AuthError::SyncStorageUnavailable),
        };
        let mut bytes = Vec::new();
        file.take(MAX_CONFIG_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        if bytes.len() as u64 >= MAX_CONFIG_BYTES {
            return Err(AuthError::SyncStorageUnavailable);
        }
        serde_json::from_slice(&bytes).map_err(|_| AuthError::SyncStorageUnavailable)
    }

    fn save(&self, root: &Path) -> Result<(), AuthError> {
        let mut file =
            tempfile::NamedTempFile::new_in(root).map_err(|_| AuthError::SyncStorageUnavailable)?;
        let bytes = serde_json::to_vec(self).map_err(|_| AuthError::SyncStorageUnavailable)?;
        if bytes.len() as u64 >= MAX_CONFIG_BYTES {
            return Err(AuthError::SyncStorageUnavailable);
        }
        file.write_all(&bytes)
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        file.persist(root.join(CONFIG))
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        Ok(())
    }

    async fn replace(&mut self, path: PathBuf) -> Result<(), AuthError> {
        let mut snapshot = Snapshot::open_file(&path, None)
            .await
            .map_err(snapshot_error)?;
        snapshot.validate_browse().await.map_err(snapshot_error)?;
        if self
            .current
            .as_ref()
            .is_some_and(|old| old.path == path && old.id == snapshot.id)
        {
            return Ok(());
        }
        self.previous = self.current.replace(Selected {
            path,
            id: snapshot.id,
            revision: Uuid::new_v4(),
        });
        Ok(())
    }

    async fn restore(&mut self) -> Result<(), AuthError> {
        let mut previous = self.previous.clone().ok_or(AuthError::ValidationFailed)?;
        let mut snapshot = Snapshot::open_file(&previous.path, Some(&previous.id))
            .await
            .map_err(snapshot_error)?;
        snapshot.validate_browse().await.map_err(snapshot_error)?;
        previous.revision = Uuid::new_v4();
        self.previous = self.current.replace(previous);
        Ok(())
    }

    async fn status(&self) -> Status {
        let result = match &self.current {
            Some(current) => Some(
                async {
                    let mut snapshot =
                        Snapshot::open_file(&current.path, Some(&current.id)).await?;
                    snapshot.validate_browse().await?;
                    Ok(snapshot)
                }
                .await,
            ),
            None => None,
        };
        let state = match &result {
            Some(Ok(_)) => "ready",
            Some(Err(SnapshotError::Invalid)) => "invalid",
            Some(Err(SnapshotError::Incompatible)) => "incompatible",
            Some(Err(SnapshotError::Unavailable)) => "unavailable",
            None => "disabled",
        };
        let snapshot = result.and_then(Result::ok);
        Status {
            state,
            path: self.current.as_ref().map(|current| current.path.clone()),
            version: snapshot.as_ref().map(|_| 1),
            bytes: snapshot.as_ref().map(|snapshot| snapshot.bytes),
            generation: snapshot.map(|snapshot| snapshot.id),
            can_restore: self.previous.is_some(),
        }
    }
}

fn snapshot_error(e: SnapshotError) -> AuthError {
    match e {
        SnapshotError::Unavailable => AuthError::CatalogSnapshotUnavailable,
        SnapshotError::Invalid => AuthError::CatalogSnapshotInvalid,
        SnapshotError::Incompatible => AuthError::CatalogSnapshotIncompatible,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Change {
    Choose,
    Disconnect,
    Restore,
}

#[tauri::command]
pub(crate) async fn device_catalog_status(
    state: State<'_, AuthClient>,
) -> Result<Status, AuthError> {
    Ok(Config::read(&state.data_root)?.status().await)
}

#[tauri::command]
pub(crate) async fn device_catalog_change(
    state: State<'_, AuthClient>,
    app: AppHandle,
    change: Change,
) -> Result<Status, AuthError> {
    #[cfg(not(windows))]
    {
        let _ = (state, app, change);
        Err(AuthError::CollectionDialogUnavailable)
    }
    #[cfg(windows)]
    {
        let _guard = state.device_catalog_change.lock().await;
        let mut config = Config::read(&state.data_root)?;
        match change {
            Change::Choose => {
                let Some(path) = super::super::collection_files::pick_path(
                    &app,
                    "MeowWave catalog\0*.sqlite\0\0",
                )
                .await?
                else {
                    return Ok(config.status().await);
                };
                config.replace(path).await?;
            }
            Change::Disconnect => {
                if config.current.is_some() {
                    config.previous = config.current.take();
                }
            }
            Change::Restore => config.restore().await?,
        }
        config.save(&state.data_root)?;
        Ok(config.status().await)
    }
}

#[cfg(test)]
mod tests;
