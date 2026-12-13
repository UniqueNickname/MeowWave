use super::*;
use crate::auth::api::send_json_bounded;

#[derive(Deserialize, Serialize, sqlx::FromRow)]
pub(crate) struct ArtistIdentity {
    id: String,
    name: String,
    discovery_id: Option<String>,
    artwork: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    followed_at: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct FollowedArtistState {
    active: bool,
    pending: bool,
    conflict: bool,
}

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

fn valid_provider_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|byte| byte.is_ascii_digit())
}

async fn resolve(
    db: &mut SqliteConnection,
    id: &str,
    discovery: bool,
) -> Result<Option<String>, AuthError> {
    if !discovery {
        return Uuid::parse_str(id)
            .map(|id| Some(id.to_string()))
            .map_err(|_| AuthError::ValidationFailed);
    }
    if !valid_provider_id(id) {
        return Err(AuthError::ValidationFailed);
    }
    sqlx::query_scalar(
        "SELECT entity_id FROM cached_entities WHERE
         (kind='follow_artist' AND json_extract(payload,'$.artist.discovery_id')=?1)
         OR (kind='follow_artist_identity' AND json_extract(payload,'$.discovery_id')=?1)
         LIMIT 1",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(storage_error)
}

async fn read_state(db: &mut SqliteConnection, id: &str) -> Result<FollowedArtistState, AuthError> {
    sqlx::query_as(
        "SELECT coalesce(
            (SELECT json_extract(payload,'$.active') FROM outbox
             WHERE kind='follow_artist' AND entity_id=?1 AND state IN ('pending','acknowledged')
             ORDER BY local_seq DESC LIMIT 1),
            (SELECT json_extract(payload,'$.active') FROM cached_entities
             WHERE kind='follow_artist' AND entity_id=?1),0) AS active,
            EXISTS(SELECT 1 FROM outbox WHERE kind='follow_artist' AND entity_id=?1
                   AND state IN ('pending','acknowledged')) AS pending,
            EXISTS(SELECT 1 FROM outbox WHERE kind='follow_artist' AND entity_id=?1
                   AND state='conflict') AS conflict
         WHERE EXISTS(SELECT 1 FROM sync_state WHERE scope='library' AND include_releases=1)",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::ServerUnreachable)
}

#[tauri::command]
pub(crate) async fn followed_artist_state(
    state: State<'_, AuthClient>,
    artist_id: String,
    discovery: bool,
) -> Result<FollowedArtistState, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    let id = resolve(&mut db, &artist_id, discovery).await?;
    read_state(&mut db, id.as_deref().unwrap_or("")).await
}

#[tauri::command]
pub(crate) async fn set_followed_artist(
    state: State<'_, AuthClient>,
    artist_id: String,
    discovery: bool,
    title: String,
    active: bool,
    operation_id: Uuid,
) -> Result<FollowedArtistState, AuthError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 256 || title.chars().any(char::is_control) {
        return Err(AuthError::ValidationFailed);
    }
    let (origin, account, device, access, known) = {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        let mut db = open_offline_database(&state, session).await?;
        let known = resolve(&mut db, &artist_id, discovery).await?;
        (
            session.origin.clone(),
            session.user.id,
            session.device,
            session.access.clone(),
            known,
        )
    };
    let imported: Option<ArtistIdentity> = if known.is_none() && active {
        let url = endpoint(
            &origin,
            &format!("v1/catalog/discovery/artists/{artist_id}/import"),
        )?;
        let identity: ArtistIdentity =
            send_json_bounded(state.http.post(url).bearer_auth(access.as_str()), 64 * 1024).await?;
        if Uuid::parse_str(&identity.id).is_err()
            || identity.discovery_id.as_deref() != Some(artist_id.as_str())
        {
            return Err(AuthError::UnexpectedResponse);
        }
        Some(identity)
    } else {
        None
    };
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    if session.origin != origin || session.user.id != account || session.device != device {
        return Err(AuthError::AuthSessionExpired);
    }
    let mut db = open_offline_database(&state, session).await?;
    let Some(id) = imported.as_ref().map(|artist| artist.id.clone()).or(known) else {
        return read_state(&mut db, "").await;
    };
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let existing: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, entity_id, payload FROM outbox WHERE op_id=?")
            .bind(operation_id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .map_err(storage_error)?;
    let payload = serde_json::json!({"active":active}).to_string();
    if let Some((kind, entity, body)) = existing {
        if kind != "follow_artist" || entity != id || body != payload {
            return Err(AuthError::SyncConflict);
        }
        return read_state(&mut tx, &id).await;
    }
    let previous = read_state(&mut tx, &id).await?;
    if previous.conflict {
        sqlx::query(
            "DELETE FROM outbox WHERE kind='follow_artist' AND entity_id=?
             AND state IN ('conflict','pending')",
        )
        .bind(&id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    let identity = imported.unwrap_or_else(|| ArtistIdentity {
        id: id.clone(),
        name: title.to_owned(),
        discovery_id: discovery.then_some(artist_id),
        artwork: None,
        followed_at: None,
    });
    let metadata = serde_json::to_string(&identity).map_err(|_| AuthError::UnexpectedResponse)?;
    sqlx::query(
        "INSERT OR IGNORE INTO cached_entities(kind,entity_id,version,payload)
         VALUES ('follow_artist_identity',?,1,?)",
    )
    .bind(&id)
    .bind(metadata)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    let version: i64 = sqlx::query_scalar(
        "SELECT max(coalesce((SELECT version FROM cached_entities
           WHERE kind='follow_artist' AND entity_id=?1),0),
           coalesce((SELECT max(confirmed_revision) FROM outbox
           WHERE kind='follow_artist' AND entity_id=?1 AND state='acknowledged'),0))",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "INSERT INTO outbox (op_id,kind,entity_id,base_version,payload)
         VALUES (?,'follow_artist',?,?,?)",
    )
    .bind(operation_id.to_string())
    .bind(&id)
    .bind(version)
    .bind(payload)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    let result = read_state(&mut tx, &id).await?;
    tx.commit().await.map_err(storage_error)?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn followed_artists(
    state: State<'_, AuthClient>,
) -> Result<Vec<ArtistIdentity>, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    sqlx::query_as(
        "WITH ids AS (
          SELECT entity_id FROM cached_entities WHERE kind='follow_artist'
          UNION SELECT entity_id FROM outbox WHERE kind='follow_artist'
            AND state IN ('pending','acknowledged')
         ), artists AS (
          SELECT ids.entity_id AS id,
            coalesce(json_extract(s.payload,'$.artist.name'),json_extract(i.payload,'$.name')) AS name,
            coalesce(json_extract(s.payload,'$.artist.discovery_id'),json_extract(i.payload,'$.discovery_id')) AS discovery_id,
            coalesce(json_extract(s.payload,'$.artist.artwork'),json_extract(i.payload,'$.artwork')) AS artwork,
            CASE WHEN EXISTS(SELECT 1 FROM outbox WHERE kind='follow_artist'
              AND entity_id=ids.entity_id AND state IN ('pending','acknowledged'))
              THEN NULL ELSE json_extract(s.payload,'$.changed_at') END AS followed_at
          FROM ids LEFT JOIN cached_entities s ON s.kind='follow_artist' AND s.entity_id=ids.entity_id
          LEFT JOIN cached_entities i ON i.kind='follow_artist_identity' AND i.entity_id=ids.entity_id
          WHERE coalesce((SELECT json_extract(payload,'$.active') FROM outbox
           WHERE kind='follow_artist' AND entity_id=ids.entity_id AND state IN ('pending','acknowledged')
           ORDER BY local_seq DESC LIMIT 1),json_extract(s.payload,'$.active'),0)=1
         ) SELECT id,name,discovery_id,artwork,followed_at FROM artists
           WHERE name IS NOT NULL ORDER BY name COLLATE NOCASE,id",
    )
    .fetch_all(&mut db)
    .await
    .map_err(storage_error)
}
