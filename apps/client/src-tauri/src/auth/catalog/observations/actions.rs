use serde::Deserialize;
use sqlx::{Connection, SqliteConnection};
use tauri::State;

use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExternalAction {
    Like,
    Download,
}

#[tauri::command]
pub(crate) async fn request_external_action(
    state: State<'_, AuthClient>,
    provider: MusicProvider,
    external_id: String,
    title: String,
    duration_ms: Option<u64>,
    action: ExternalAction,
) -> Result<(), AuthError> {
    if matches!(action, ExternalAction::Download)
        && !duration_ms.is_some_and(|duration| (1..=1_200_000).contains(&duration))
    {
        return Err(AuthError::ValidationFailed);
    }
    let scope = crate::auth::catalog::external::profile_scope(&state).await?;
    let _lease = hold_profile_scope(&state, &scope).await?;
    let mut db = open_database(&scope.path).await?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(storage_error)?;
    insert(
        &mut tx,
        scope.device,
        provider,
        &external_id,
        &title,
        duration_ms,
    )
    .await?;
    match action {
        ExternalAction::Like => {
            sqlx::query(
                "UPDATE provider_observations SET like_op=coalesce(like_op, ?)
                 WHERE device_id=? AND provider=? AND external_key=?",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(scope.device.to_string())
            .bind(provider.as_str())
            .bind(&external_id)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        }
        ExternalAction::Download => {
            sqlx::query(
                "UPDATE provider_observations SET download_requested=1, download_after=0
                 WHERE device_id=? AND provider=? AND external_key=?",
            )
            .bind(scope.device.to_string())
            .bind(provider.as_str())
            .bind(&external_id)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        }
    }
    tx.commit().await.map_err(storage_error)
}

pub(super) async fn reconcile_likes(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<(), AuthError> {
    let pending: Option<(String, String)> = sqlx::query_as(
        "SELECT recording_id,like_op FROM provider_observations p
         WHERE device_id=? AND like_op IS NOT NULL
           AND EXISTS(SELECT 1 FROM cached_entities r WHERE r.kind='recording'
                      AND r.entity_id=p.recording_id)
           AND EXISTS(SELECT 1 FROM sync_state WHERE scope='library' AND include_likes=1)
         ORDER BY operation_id LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(&mut *db)
    .await
    .map_err(storage_error)?;
    let Some((recording, operation)) = pending else {
        return Ok(());
    };
    let parse = |id: &str| Uuid::parse_str(id).map_err(|_| AuthError::SyncStorageUnavailable);
    crate::auth::likes::enqueue(db, parse(&recording)?, parse(&operation)?, true).await?;
    sqlx::query("UPDATE provider_observations SET like_op=NULL WHERE device_id=? AND like_op=?")
        .bind(device.to_string())
        .bind(operation)
        .execute(db)
        .await
        .map_err(storage_error)?;
    Ok(())
}
