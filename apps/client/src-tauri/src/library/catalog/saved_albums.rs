use super::*;

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct SavedAlbumState {
    active: bool,
    pending: bool,
    conflict: bool,
}

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

pub(super) async fn read_state(
    db: &mut SqliteConnection,
    id: Uuid,
) -> Result<SavedAlbumState, AuthError> {
    sqlx::query_as(
        "SELECT coalesce(
            (SELECT json_extract(payload,'$.active') FROM outbox
             WHERE kind='save_album' AND entity_id=?1 AND state IN ('pending','acknowledged')
             ORDER BY local_seq DESC LIMIT 1),
            (SELECT json_extract(payload,'$.active') FROM cached_entities
             WHERE kind='save_album' AND entity_id=?1),0) AS active,
            EXISTS(SELECT 1 FROM outbox WHERE kind='save_album' AND entity_id=?1
                   AND state IN ('pending','acknowledged')) AS pending,
            EXISTS(SELECT 1 FROM outbox WHERE kind='save_album' AND entity_id=?1
                   AND state='conflict') AS conflict
         WHERE EXISTS(SELECT 1 FROM sync_state WHERE scope='library' AND include_releases=1)",
    )
    .bind(id.to_string())
    .fetch_optional(db)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::ServerUnreachable)
}

#[tauri::command]
pub(crate) async fn saved_album_state(
    state: State<'_, AuthClient>,
    group_id: Uuid,
) -> Result<SavedAlbumState, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    read_state(&mut db, group_id).await
}

#[tauri::command]
pub(crate) async fn set_saved_album(
    state: State<'_, AuthClient>,
    group_id: Uuid,
    active: bool,
    operation_id: Uuid,
) -> Result<SavedAlbumState, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    enqueue(&mut db, group_id, active, operation_id).await
}

pub(super) async fn enqueue(
    db: &mut SqliteConnection,
    group_id: Uuid,
    active: bool,
    operation_id: Uuid,
) -> Result<SavedAlbumState, AuthError> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let id = group_id.to_string();
    let existing: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, payload FROM outbox WHERE op_id=?")
            .bind(operation_id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage_error)?;
    let payload = serde_json::json!({"active":active}).to_string();
    if let Some((kind, entity, body)) = existing {
        if kind != "save_album" || entity != id || body != payload {
            return Err(AuthError::SyncConflict);
        }
        return read_state(&mut tx, group_id).await;
    }
    let current = read_state(&mut tx, group_id).await?;
    if current.conflict {
        // Explicit user retry replaces conflicted and dependent unsent intents.
        sqlx::query(
            "DELETE FROM outbox WHERE kind='save_album' AND entity_id=?
             AND state IN ('conflict','pending')",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    let version: i64 = sqlx::query_scalar(
        "SELECT max(coalesce((SELECT version FROM cached_entities
           WHERE kind='save_album' AND entity_id=?1),0),
           coalesce((SELECT max(confirmed_revision) FROM outbox
           WHERE kind='save_album' AND entity_id=?1 AND state='acknowledged'),0))
         WHERE EXISTS(SELECT 1 FROM cached_entities WHERE kind='release'
           AND json_extract(payload,'$.release.group_id')=?1
           AND json_extract(payload,'$.release.type')='album')",
    )
    .bind(&id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::SyncConflict)?;
    sqlx::query(
        "INSERT INTO outbox (op_id,kind,entity_id,base_version,payload)
         VALUES (?,'save_album',?,?,?)",
    )
    .bind(operation_id.to_string())
    .bind(&id)
    .bind(version)
    .bind(payload)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    let result = read_state(&mut tx, group_id).await?;
    tx.commit().await.map_err(storage_error)?;
    Ok(result)
}

pub(super) async fn page(
    state: &AuthClient,
    session: &Session,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let mut db = open_offline_database(state, session).await?;
    let mut tx = db.begin().await.map_err(storage_error)?;
    let checkpoint: String = sqlx::query_scalar(
        "SELECT cursor FROM sync_state WHERE scope='library' AND include_releases=1",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::ServerUnreachable)?;
    let edits: Vec<i64> = sqlx::query_scalar(
        "SELECT local_seq FROM outbox WHERE kind='save_album' ORDER BY local_seq",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(storage_error)?;
    let tag = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!(
            "albums/{}\0{}\0{checkpoint}\0{edits:?}",
            session.origin, session.user.id
        )
        .as_bytes(),
    );
    let offset = if let Some(cursor) = cursor {
        let (version, offset) = cursor
            .strip_prefix("albums:")
            .and_then(|cursor| cursor.split_once(':'))
            .ok_or(AuthError::ValidationFailed)?;
        if Uuid::parse_str(version).ok() != Some(tag) {
            return Err(AuthError::SyncConflict);
        }
        offset
            .parse::<i64>()
            .ok()
            .filter(|offset| *offset > 0)
            .ok_or(AuthError::ValidationFailed)?
    } else {
        0
    };
    let mut payloads: Vec<String> = sqlx::query_scalar(
        "WITH releases AS (
           SELECT entity_id,json_extract(payload,'$.release') AS body,
                  json_extract(payload,'$.release.group_id') AS group_id,
                  row_number() OVER (PARTITION BY json_extract(payload,'$.release.group_id')
                    ORDER BY entity_id) AS priority
           FROM cached_entities WHERE kind='release'
             AND json_extract(payload,'$.release.type')='album'
         )
         SELECT json_patch(body, json_object('saved_at', CASE WHEN EXISTS(
           SELECT 1 FROM outbox WHERE kind='save_album' AND entity_id=r.group_id
             AND state IN ('pending','acknowledged'))
           THEN NULL ELSE (SELECT json_extract(payload,'$.changed_at') FROM cached_entities
             WHERE kind='save_album' AND entity_id=r.group_id) END))
         FROM releases r WHERE priority=1 AND coalesce(
           (SELECT json_extract(payload,'$.active') FROM outbox
            WHERE kind='save_album' AND entity_id=r.group_id
              AND state IN ('pending','acknowledged') ORDER BY local_seq DESC LIMIT 1),
           (SELECT json_extract(payload,'$.active') FROM cached_entities
            WHERE kind='save_album' AND entity_id=r.group_id),0)=1
         ORDER BY json_extract(body,'$.title'),entity_id LIMIT ? OFFSET ?",
    )
    .bind(PAGE_SIZE + 1)
    .bind(offset)
    .fetch_all(&mut *tx)
    .await
    .map_err(storage_error)?;
    let next_cursor = (payloads.len() > PAGE_SIZE as usize)
        .then(|| format!("albums:{tag}:{}", offset + PAGE_SIZE));
    payloads.truncate(PAGE_SIZE as usize);
    let items = payloads
        .into_iter()
        .map(|payload| {
            serde_json::from_str::<Release>(&payload)
                .map(|release| CatalogEntry::Release { release })
                .map_err(|_| AuthError::SyncStorageUnavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CatalogPage {
        items,
        next_cursor,
        release: None,
        cached: true,
        likes_pending: !edits.is_empty(),
        snapshot_status: None,
        suggested_query: None,
        catalog_entity: None,
        device_snapshot: false,
    })
}
