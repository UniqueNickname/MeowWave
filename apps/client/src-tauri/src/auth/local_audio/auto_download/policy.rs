use super::*;
use crate::downloads::{AutoDownloadPolicy, AutoDownloadSettings};

async fn read_row(
    database: &mut SqliteConnection,
    device: Uuid,
) -> Result<AutoDownloadPolicy, AudioError> {
    sqlx::query("INSERT OR IGNORE INTO auto_download_policy (device_id) VALUES (?)")
        .bind(device.to_string())
        .execute(&mut *database)
        .await
        .map_err(storage_error)?;
    sqlx::query_as(
        "SELECT enabled,max_managed_bytes,reserve_free_bytes FROM auto_download_policy
         WHERE device_id=?",
    )
    .bind(device.to_string())
    .fetch_one(database)
    .await
    .map_err(storage_error)
}

fn ensure_directory(path: &Path) -> bool {
    std::fs::create_dir_all(path).is_ok() && path.is_dir()
}

pub(crate) async fn read(auth: &AuthClient) -> Result<AutoDownloadSettings, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let policy = read_row(&mut profile.database, profile.device).await?;
    let used_bytes = sqlx::query_scalar("SELECT coalesce(sum(size_bytes), 0) FROM managed_audio")
        .fetch_one(&mut profile.database)
        .await
        .map_err(storage_error)?;
    let directory = profile.managed_directory()?;
    let storage_directory_available = ensure_directory(&directory);
    let storage_directory = directory.to_string_lossy().into_owned();
    Ok(AutoDownloadSettings {
        policy,
        used_bytes,
        storage_directory,
        storage_directory_available,
        migration_cleanup_pending: false,
        storage_root: profile
            .managed_root
            .as_ref()
            .map(|root| root.to_string_lossy().into_owned()),
    })
}

pub(crate) async fn write(
    auth: &AuthClient,
    policy: AutoDownloadPolicy,
) -> Result<AutoDownloadPolicy, AudioError> {
    if !(0..=1_099_511_627_776).contains(&policy.max_managed_bytes)
        || !(0..=1_099_511_627_776).contains(&policy.reserve_free_bytes)
    {
        return Err(AudioError::AudioUnavailable);
    }
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let mut tx = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    sqlx::query(
        "INSERT INTO auto_download_policy (device_id,enabled,max_managed_bytes,reserve_free_bytes)
         VALUES (?,?,?,?) ON CONFLICT(device_id) DO UPDATE SET enabled=excluded.enabled,
         max_managed_bytes=excluded.max_managed_bytes,reserve_free_bytes=excluded.reserve_free_bytes",
    )
    .bind(profile.device.to_string())
    .bind(policy.enabled)
    .bind(policy.max_managed_bytes)
    .bind(policy.reserve_free_bytes)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "UPDATE auto_download_intents SET next_attempt_at=0 WHERE device_id=? AND suppressed=0",
    )
    .bind(profile.device.to_string())
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    Ok(policy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::sync_snapshot::open_database;

    #[test]
    fn managed_directory_is_created_before_first_download() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("profile").join("managed-audio");
        assert!(!directory.exists());
        assert!(ensure_directory(&directory));
        assert!(directory.is_dir());
        assert!(ensure_directory(&directory));
        let blocked = root.path().join("blocked");
        std::fs::write(&blocked, b"not a directory").unwrap();
        assert!(!ensure_directory(&blocked));
    }

    #[test]
    fn policy_is_device_local_and_durable() {
        tauri::async_runtime::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("profile.sqlite");
            let mut db = open_database(&path).await.unwrap();
            let [first, second] = [Uuid::new_v4(), Uuid::new_v4()];
            assert!(read_row(&mut db, first).await.unwrap().enabled);
            sqlx::query(
                "UPDATE auto_download_policy SET enabled=0,max_managed_bytes=0 WHERE device_id=?",
            )
            .bind(first.to_string())
            .execute(&mut db)
            .await
            .unwrap();
            db.close().await.unwrap();
            let mut db = open_database(&path).await.unwrap();
            let policy = read_row(&mut db, first).await.unwrap();
            assert!(!policy.enabled);
            assert_eq!(policy.max_managed_bytes, 0);
            assert!(read_row(&mut db, second).await.unwrap().enabled);
        });
    }
}
