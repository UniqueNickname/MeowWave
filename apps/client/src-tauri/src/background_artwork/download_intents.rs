//! Durable artwork intents for newly committed managed audio. No network
//! request is part of the audio write transaction.
use super::{bitmap, decode, resolve, AuthClient, AuthError, ProfileScope};
use crate::library::{
    catalog::artwork, local_profile::hold_profile_scope, profile_db::open_database,
};
use tokio::sync::Notify;

pub(super) static WAKE: Notify = Notify::const_new();

#[cfg(windows)]
pub(crate) fn notify() {
    WAKE.notify_one();
}

#[cfg(any(windows, test))]
pub(crate) async fn enqueue(
    db: &mut sqlx::SqliteConnection,
    recording_id: &str,
    asset_id: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO background_artwork_download_intents(recording_id,asset_id)
                 VALUES (?,?) ON CONFLICT(recording_id) DO UPDATE SET asset_id=excluded.asset_id,next_attempt=0")
        .bind(recording_id)
        .bind(asset_id)
        .execute(db)
        .await?;
    Ok(())
}

fn clock() -> Result<i64, AuthError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_secs()).ok())
        .ok_or(AuthError::UnexpectedResponse)
}

#[derive(sqlx::FromRow)]
struct Intent {
    recording_id: String,
    asset_id: String,
}

async fn next(state: &AuthClient, scope: &ProfileScope) -> Result<Option<Intent>, AuthError> {
    let mut db = open_database(&scope.path).await?;
    let now = clock()?;
    let _lease = hold_profile_scope(state, scope).await?;
    // Do not keep an intent after the song has been deleted or replaced.
    // The asset_id guard also protects an in-flight intent from a new save.
    sqlx::query("DELETE FROM background_artwork_download_intents AS i
                 WHERE NOT EXISTS(SELECT 1 FROM managed_audio a WHERE a.recording_id=i.recording_id AND a.asset_id=i.asset_id)")
        .execute(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    let intent: Option<Intent> = sqlx::query_as(
        "SELECT recording_id,asset_id FROM background_artwork_download_intents
         WHERE next_attempt<=? ORDER BY next_attempt,recording_id LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    if let Some(row) = &intent {
        // The bounded retry window avoids hammering an offline server or a
        // recording without a usable cover, and leaves other rows eligible.
        sqlx::query("UPDATE background_artwork_download_intents SET next_attempt=? WHERE recording_id=? AND asset_id=?")
            .bind(now+300).bind(&row.recording_id).bind(&row.asset_id)
            .execute(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    Ok(intent)
}

async fn finish(state: &AuthClient, scope: &ProfileScope, row: &Intent) -> Result<(), AuthError> {
    let mut db = open_database(&scope.path).await?;
    let _lease = hold_profile_scope(state, scope).await?;
    sqlx::query(
        "DELETE FROM background_artwork_download_intents WHERE recording_id=? AND asset_id=?",
    )
    .bind(&row.recording_id)
    .bind(&row.asset_id)
    .execute(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(())
}

/// One intent is prepared per pass; another process-local notice drains the
/// remaining due jobs. Unresolved requests keep their durable intent.
pub(super) async fn process(state: &AuthClient, scope: &ProfileScope) -> Result<(), AuthError> {
    let Some(row) = next(state, scope).await? else {
        return Ok(());
    };
    WAKE.notify_one();
    let image =
        artwork::local_image(state, scope, &format!("recordings/{}", row.recording_id)).await?;
    #[cfg(windows)]
    let image = match image {
        Some(image) => Some(image),
        None => match uuid::Uuid::parse_str(&row.recording_id) {
            Ok(id) => artwork::download_cover(state, scope, artwork::Kind::Recording, id).await?,
            Err(_) => None,
        },
    };
    let Some(image) = image else {
        return Ok(());
    };
    let size = tauri::async_runtime::spawn_blocking(move || {
        let bytes = decode(&image)?;
        let image = bitmap(&bytes)?;
        Some((bytes, image.width().max(image.height())))
    })
    .await
    .ok()
    .flatten();
    let Some((bytes, side)) = size else {
        return Ok(());
    };
    let _ = super::metadata::recording(state, scope, &row.recording_id, &bytes).await;
    // Large verified originals are already suitable as backgrounds.
    if side >= 1536 || resolve(state, scope, bytes, true, false).await?.is_some() {
        finish(state, scope, &row).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn download_intent_is_atomic_and_only_new_commits_enqueue() {
        let mut db = sqlx::SqliteConnection::connect(":memory:").await.unwrap();
        sqlx::raw_sql(
            "PRAGMA foreign_keys=ON;
            CREATE TABLE managed_audio(recording_id TEXT PRIMARY KEY, asset_id TEXT);
            INSERT INTO managed_audio VALUES ('old','old-asset'),('new','new-asset');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../migrations/0080_background_artwork_download_intents.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let mut tx = db.begin().await.unwrap();
        enqueue(&mut tx, "new", "new-asset").await.unwrap();
        tx.rollback().await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM background_artwork_download_intents")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(count, 0);
        enqueue(&mut db, "new", "new-asset").await.unwrap();
        enqueue(&mut db, "new", "replacement").await.unwrap();
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT recording_id,asset_id FROM background_artwork_download_intents")
                .fetch_all(&mut db)
                .await
                .unwrap();
        assert_eq!(rows, vec![("new".into(), "replacement".into())]);
        sqlx::query("DELETE FROM managed_audio WHERE recording_id='new'")
            .execute(&mut db)
            .await
            .unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM background_artwork_download_intents")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(count, 0);
    }
}
