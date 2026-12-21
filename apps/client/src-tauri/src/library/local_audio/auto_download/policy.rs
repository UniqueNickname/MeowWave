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
        "SELECT enabled,auto_cleanup_enabled,max_managed_bytes,reserve_free_bytes FROM auto_download_policy
         WHERE device_id=?",
    )
    .bind(device.to_string())
    .fetch_one(database)
    .await
    .map_err(storage_error)
}

pub(crate) async fn cleanup_enabled(
    database: &mut SqliteConnection,
    device: Uuid,
) -> Result<bool, AudioError> {
    sqlx::query_scalar(
        "SELECT coalesce((SELECT auto_cleanup_enabled FROM auto_download_policy WHERE device_id=?), 1)",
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
    let _suspension = (!policy.auto_cleanup_enabled).then(|| auth.wake.suspend_cleanup());
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    write_row(&mut profile.database, profile.device, &policy).await?;
    auth.wake.notice(crate::profile_work::wake::Lane::Reports);
    auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
    auth.wake
        .notice(crate::profile_work::wake::Lane::Maintenance);
    Ok(policy)
}

async fn write_row(
    database: &mut SqliteConnection,
    device: Uuid,
    policy: &AutoDownloadPolicy,
) -> Result<(), AudioError> {
    let mut tx = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    sqlx::query(
        "INSERT INTO auto_download_policy (device_id,enabled,auto_cleanup_enabled,max_managed_bytes,reserve_free_bytes)
         VALUES (?,?,?,?,?) ON CONFLICT(device_id) DO UPDATE SET enabled=excluded.enabled,
         auto_cleanup_enabled=excluded.auto_cleanup_enabled,
         max_managed_bytes=excluded.max_managed_bytes,reserve_free_bytes=excluded.reserve_free_bytes",
    )
    .bind(device.to_string())
    .bind(policy.enabled)
    .bind(policy.auto_cleanup_enabled)
    .bind(policy.max_managed_bytes)
    .bind(policy.reserve_free_bytes)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    crate::library::storage_audio_sync::policy(&mut tx, device, policy.enabled)
        .await
        .map_err(storage_error)?;
    if !policy.auto_cleanup_enabled {
        // Disabled time must not count as continuous evidence for deletion.
        sqlx::query("DELETE FROM managed_retention")
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
    }
    sqlx::query(
        "UPDATE auto_download_intents SET next_attempt_at=0 WHERE device_id=? AND suppressed=0",
    )
    .bind(device.to_string())
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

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
    fn cleanup_policy_is_device_local_and_resets_evidence_without_removing_audio() {
        tauri::async_runtime::block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("profile.sqlite");
            let mut db = open_database(&path).await.unwrap();
            let [first, second] = [Uuid::new_v4(), Uuid::new_v4()];
            assert!(cleanup_enabled(&mut db, first).await.unwrap());
            let mut policy = read_row(&mut db, first).await.unwrap();
            assert!(policy.auto_cleanup_enabled);
            sqlx::query(
                "INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path)
                 VALUES ('track','asset','Track',1,zeroblob(32),1,0,'Track.m4a')",
            )
            .execute(&mut db)
            .await
            .unwrap();
            sqlx::query("INSERT INTO managed_retention VALUES ('track','revision',1,2,2)")
                .execute(&mut db)
                .await
                .unwrap();

            policy.auto_cleanup_enabled = false;
            write_row(&mut db, first, &policy).await.unwrap();
            db.close().await.unwrap();

            let mut db = open_database(&path).await.unwrap();
            assert!(!cleanup_enabled(&mut db, first).await.unwrap());
            assert!(!read_row(&mut db, first).await.unwrap().auto_cleanup_enabled);
            assert!(cleanup_enabled(&mut db, second).await.unwrap());
            assert!(
                read_row(&mut db, second)
                    .await
                    .unwrap()
                    .auto_cleanup_enabled
            );
            assert!(read_row(&mut db, first).await.unwrap().enabled);
            let observations: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_retention")
                .fetch_one(&mut db)
                .await
                .unwrap();
            let audio: i64 = sqlx::query_scalar("SELECT count(*) FROM managed_audio")
                .fetch_one(&mut db)
                .await
                .unwrap();
            assert_eq!(observations, 0);
            assert_eq!(audio, 1);

            policy.auto_cleanup_enabled = true;
            write_row(&mut db, first, &policy).await.unwrap();
            assert!(cleanup_enabled(&mut db, first).await.unwrap());
        });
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
