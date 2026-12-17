use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{AuthClient, LocalAudioProfile, Scope};
use crate::audio::AudioError;

pub(super) use crate::profile_work::MAX_ANALYSIS_PARALLELISM as MAX_PARALLELISM;

pub(super) async fn read(db: &mut SqliteConnection, device: Uuid) -> Result<u8, sqlx::Error> {
    let value: Option<i64> =
        sqlx::query_scalar("SELECT parallelism FROM embedding_analysis_settings WHERE device_id=?")
            .bind(device.to_string())
            .fetch_optional(db)
            .await?;
    Ok(value.unwrap_or(1).clamp(1, i64::from(MAX_PARALLELISM)) as u8)
}

pub(crate) async fn write(auth: &AuthClient, parallelism: u8) -> Result<(), AudioError> {
    if !(1..=MAX_PARALLELISM).contains(&parallelism) {
        return Err(AudioError::AudioUnavailable);
    }
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    sqlx::query(
        "INSERT INTO embedding_analysis_settings (device_id,parallelism) VALUES (?,?)
         ON CONFLICT(device_id) DO UPDATE SET parallelism=excluded.parallelism",
    )
    .bind(profile.device.to_string())
    .bind(i64::from(parallelism))
    .execute(&mut profile.database)
    .await
    .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let scope = Scope {
        path: profile.path.clone(),
        device: profile.device,
    };
    auth.work
        .analysis_activity
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .set_limit(&scope, parallelism);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;
    use sqlx::Connection;

    #[tokio::test]
    async fn preference_is_persistent_and_device_scoped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let device = Uuid::new_v4();
        let mut db = open_database(&path).await.unwrap();
        assert_eq!(read(&mut db, device).await.unwrap(), 1);
        sqlx::query("INSERT INTO embedding_analysis_settings VALUES (?,20)")
            .bind(device.to_string())
            .execute(&mut db)
            .await
            .unwrap();
        assert!(
            sqlx::query("UPDATE embedding_analysis_settings SET parallelism=21")
                .execute(&mut db)
                .await
                .is_err()
        );
        db.close().await.unwrap();
        let mut db = open_database(&path).await.unwrap();
        assert_eq!(read(&mut db, device).await.unwrap(), 20);
        assert_eq!(read(&mut db, Uuid::new_v4()).await.unwrap(), 1);
    }
}
