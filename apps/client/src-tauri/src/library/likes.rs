use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection};
use tauri::State;
use uuid::Uuid;

use super::{profile_db::open_offline_database, AuthClient, AuthError};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DesiredLike {
    pub(super) active: bool,
}

#[tauri::command]
pub(crate) async fn set_liked(
    state: State<'_, AuthClient>,
    recording_id: Uuid,
    operation_id: Uuid,
    active: bool,
) -> Result<(), AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = open_offline_database(&state, session).await?;
    enqueue(&mut database, recording_id, operation_id, active).await
}

pub(super) async fn enqueue(
    database: &mut SqliteConnection,
    recording_id: Uuid,
    operation_id: Uuid,
    active: bool,
) -> Result<(), AuthError> {
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    enqueue_in_transaction(&mut transaction, recording_id, operation_id, active).await?;
    transaction.commit().await.map_err(storage_error)
}

pub(super) async fn enqueue_in_transaction(
    database: &mut SqliteConnection,
    recording_id: Uuid,
    operation_id: Uuid,
    active: bool,
) -> Result<(), AuthError> {
    let id = recording_id.to_string();
    let key = operation_id.to_string();
    let payload = serde_json::json!({"active": active}).to_string();
    let saved: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, payload FROM outbox WHERE op_id = ?")
            .bind(&key)
            .fetch_optional(&mut *database)
            .await
            .map_err(storage_error)?;
    if let Some((kind, entity, previous)) = saved {
        return if kind == "like" && entity == id && previous == payload {
            Ok(())
        } else {
            Err(AuthError::SyncConflict)
        };
    }
    let conflict: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox WHERE kind = 'like' AND entity_id = ? AND state = 'conflict')",
    ).bind(&id).fetch_one(&mut *database).await.map_err(storage_error)?;
    if conflict {
        return Err(AuthError::OutboxConflict);
    }
    let version = base_version(database, &id).await?;
    insert(database, &id, &key, version, &payload).await
}

async fn base_version(database: &mut SqliteConnection, id: &str) -> Result<i64, AuthError> {
    sqlx::query_scalar(
        "SELECT max(
            coalesce((SELECT version FROM cached_entities WHERE kind = 'like' AND entity_id = ?1), 0),
            coalesce((SELECT max(confirmed_revision) FROM outbox
                      WHERE kind = 'like' AND entity_id = ?1 AND state = 'acknowledged'
                        AND confirmed_entity_id = ?1), 0))
         WHERE EXISTS(SELECT 1 FROM sync_state WHERE scope = 'library' AND include_likes = 1)
           AND EXISTS(SELECT 1 FROM cached_entities WHERE kind = 'recording' AND entity_id = ?1)",
    ).bind(id).fetch_optional(database).await.map_err(storage_error)?.ok_or(AuthError::SyncConflict)
}

async fn insert(
    database: &mut SqliteConnection,
    id: &str,
    key: &str,
    version: i64,
    payload: &str,
) -> Result<(), AuthError> {
    sqlx::query("INSERT INTO outbox (op_id, kind, entity_id, base_version, payload) VALUES (?, 'like', ?, ?, ?)")
        .bind(key).bind(id).bind(version).bind(payload).execute(database).await.map_err(storage_error)?;
    Ok(())
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct LikeConflict {
    recording_id: String,
    title: Option<String>,
    active: bool,
    current_active: bool,
    current_revision: Option<i64>,
}

#[tauri::command]
pub(crate) async fn like_conflicts(
    state: State<'_, AuthClient>,
) -> Result<Vec<LikeConflict>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let path = super::profile_db::profile_path(&state.data_root, &session.origin, session.user.id)?;
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Ok(Vec::new());
    }
    let mut database = open_offline_database(&state, session).await?;
    read_conflicts(&mut database).await
}

async fn read_conflicts(database: &mut SqliteConnection) -> Result<Vec<LikeConflict>, AuthError> {
    sqlx::query_as(
        "SELECT o.entity_id AS recording_id, json_extract(r.payload, '$.title') AS title,
                json_extract(o.payload, '$.active') AS active,
                coalesce(json_extract(l.payload, '$.active'), 0) AS current_active,
                CASE WHEN r.entity_id IS NOT NULL THEN coalesce(l.version, 0) END AS current_revision
         FROM outbox o LEFT JOIN cached_entities r ON r.kind = 'recording' AND r.entity_id = o.entity_id
                       LEFT JOIN cached_entities l ON l.kind = 'like' AND l.entity_id = o.entity_id
         WHERE o.local_seq IN (
             SELECT max(p.local_seq) FROM outbox p WHERE p.kind = 'like' AND p.state IN ('pending', 'conflict')
               AND EXISTS(SELECT 1 FROM outbox c WHERE c.kind = 'like' AND c.entity_id = p.entity_id AND c.state = 'conflict')
             GROUP BY p.entity_id
         ) ORDER BY o.local_seq",
    ).fetch_all(database).await.map_err(storage_error)
}

#[tauri::command]
pub(crate) async fn resolve_like(
    state: State<'_, AuthClient>,
    recording_id: Uuid,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let _run = state
        .work
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut database = open_offline_database(&state, session).await?;
    resolve(&mut database, recording_id, revision).await
}

async fn resolve(
    database: &mut SqliteConnection,
    recording_id: Uuid,
    revision: Option<i64>,
) -> Result<(), AuthError> {
    let id = recording_id.to_string();
    let mut transaction = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let payload: String = sqlx::query_scalar(
        "SELECT p.payload FROM outbox p WHERE p.kind = 'like' AND p.entity_id = ?1
           AND p.state IN ('pending', 'conflict')
           AND EXISTS(SELECT 1 FROM outbox WHERE kind = 'like' AND entity_id = ?1 AND state = 'conflict')
         ORDER BY p.local_seq DESC LIMIT 1",
    ).bind(&id).fetch_optional(&mut *transaction).await.map_err(storage_error)?.ok_or(AuthError::SyncConflict)?;
    if let Some(revision) = revision {
        if base_version(&mut transaction, &id).await? != revision {
            return Err(AuthError::SyncConflict);
        }
    }
    sqlx::query("DELETE FROM outbox WHERE kind = 'like' AND entity_id = ? AND state IN ('conflict', 'pending')")
        .bind(&id)
        .execute(&mut *transaction).await.map_err(storage_error)?;
    if let Some(revision) = revision {
        insert(
            &mut transaction,
            &id,
            &Uuid::new_v4().to_string(),
            revision,
            &payload,
        )
        .await?;
    }
    transaction.commit().await.map_err(storage_error)
}

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

    #[test]
    fn conflict_review_preserves_intent_and_retries_with_a_new_key() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let mut database = open_database(&directory.path().join("sync.sqlite"))
                .await
                .unwrap();
            let recording = Uuid::new_v4();
            sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, '{}')")
                .bind(recording.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            sqlx::query("INSERT INTO sync_state (scope,cursor,written_at,include_likes) VALUES ('library','before',0,1)")
                .execute(&mut database).await.unwrap();
            let original = Uuid::new_v4();
            enqueue(&mut database, recording, original, true)
                .await
                .unwrap();
            let latest = Uuid::new_v4();
            enqueue(&mut database, recording, latest, false)
                .await
                .unwrap();
            sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
                .bind(original.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            sqlx::query("INSERT INTO cached_entities VALUES ('like', ?, 2, '{\"active\":true}')")
                .bind(recording.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            let conflicts = read_conflicts(&mut database).await.unwrap();
            assert_eq!(conflicts.len(), 1);
            assert!(!conflicts[0].active);
            assert!(conflicts[0].current_active);
            assert_eq!(conflicts[0].current_revision, Some(2));
            let projected: i64 = sqlx::query_scalar("SELECT count(*) FROM pending_likes")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(projected, 0);
            assert_eq!(
                resolve(&mut database, recording, Some(1)).await,
                Err(AuthError::SyncConflict)
            );
            resolve(&mut database, recording, Some(2)).await.unwrap();
            let (key, version, active): (String, i64, bool) = sqlx::query_as(
                "SELECT op_id, base_version, json_extract(payload, '$.active') FROM outbox",
            )
            .fetch_one(&mut database)
            .await
            .unwrap();
            assert_ne!(key, latest.to_string());
            assert_eq!((version, active), (2, false));
            assert!(read_conflicts(&mut database).await.unwrap().is_empty());
        });
    }
}
