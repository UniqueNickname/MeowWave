use sqlx::{Connection, SqliteConnection};

use super::*;
use crate::downloads::ExternalAction;

pub(crate) async fn request_external_action(
    state: &AuthClient,
    provider: MusicProvider,
    external_id: String,
    title: String,
    duration_ms: Option<u64>,
    action: ExternalAction,
    metadata: Option<super::super::display_metadata::DisplayMetadata>,
) -> Result<(), AuthError> {
    if matches!(action, ExternalAction::Download)
        && !duration_ms.is_some_and(|duration| (1..=1_200_000).contains(&duration))
    {
        return Err(AuthError::ValidationFailed);
    }
    let scope = crate::auth::catalog::external::profile_scope(state).await?;
    let _lease = hold_profile_scope(state, &scope).await?;
    let mut db = open_database(&scope.path).await?;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    insert(
        &mut tx,
        scope.device,
        provider,
        &external_id,
        &title,
        duration_ms,
    )
    .await?;
    if let Some(metadata) = metadata {
        super::super::display_metadata::save(
            &mut tx,
            scope.device,
            provider,
            &external_id,
            metadata,
        )
        .await
        .map_err(storage_error)?;
    }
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
                "UPDATE provider_observations SET download_requested=1, download_after=0,
                 next_attempt_at=0, download_error=NULL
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
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let pending: Option<(String, String)> = sqlx::query_as(
        "WITH RECURSIVE candidates(id,op) AS (
           SELECT recording_id,like_op FROM provider_observations
           WHERE device_id=? AND like_op IS NOT NULL AND recording_id IS NOT NULL
           UNION
           SELECT json_extract(r.payload,'$.recording_id'),c.op
           FROM candidates c JOIN cached_entities r
             ON r.kind='recording_redirect' AND r.entity_id=c.id
         )
         SELECT c.id,c.op FROM candidates c JOIN cached_entities r
           ON r.kind='recording' AND r.entity_id=c.id
         WHERE EXISTS(SELECT 1 FROM sync_state WHERE scope='library' AND include_likes=1)
           AND NOT EXISTS(SELECT 1 FROM cached_entities d
                          WHERE d.kind='recording_redirect' AND d.entity_id=c.id)
           AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.kind='like'
                          AND o.entity_id=c.id AND o.state='conflict')
         ORDER BY c.op LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?;
    if let Some((recording, operation)) = pending {
        let parse = |id: &str| Uuid::parse_str(id).map_err(|_| AuthError::SyncStorageUnavailable);
        crate::auth::likes::enqueue_in_transaction(
            &mut tx,
            parse(&recording)?,
            parse(&operation)?,
            true,
        )
        .await?;
        sqlx::query(
            "UPDATE provider_observations SET like_op=NULL WHERE device_id=? AND like_op=?",
        )
        .bind(device.to_string())
        .bind(operation)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    tx.commit().await.map_err(storage_error)
}
