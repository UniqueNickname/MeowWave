use serde_json::{json, Value};

use super::{saved_albums, *};
use crate::auth::api::send_json_bounded;

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

fn validate(id: &str) -> Result<(), AuthError> {
    if !(1..=20).contains(&id.len())
        || id.starts_with('0')
        || !id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AuthError::ValidationFailed);
    }
    Ok(())
}

async fn group(db: &mut SqliteConnection, provider_id: &str) -> Result<Option<Uuid>, AuthError> {
    let group: Option<String> = sqlx::query_scalar(
        "SELECT json_extract(payload,'$.release.group_id') FROM cached_entities
         WHERE kind='release' AND json_extract(payload,'$.release.discovery_id')=?
         AND json_extract(payload,'$.release.type')='album' LIMIT 1",
    )
    .bind(provider_id)
    .fetch_optional(db)
    .await
    .map_err(storage_error)?;
    group
        .map(|id| Uuid::parse_str(&id).map_err(|_| AuthError::UnexpectedResponse))
        .transpose()
}

#[tauri::command]
pub(crate) async fn discovery_album_state(
    state: State<'_, AuthClient>,
    album_id: String,
) -> Result<saved_albums::SavedAlbumState, AuthError> {
    validate(&album_id)?;
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    let id = group(&mut db, &album_id).await?.unwrap_or(Uuid::nil());
    saved_albums::read_state(&mut db, id).await
}

#[tauri::command]
pub(crate) async fn set_discovery_album(
    state: State<'_, AuthClient>,
    album_id: String,
    active: bool,
    operation_id: Uuid,
) -> Result<saved_albums::SavedAlbumState, AuthError> {
    validate(&album_id)?;
    let (origin, account, device, access) = {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        let mut db = open_offline_database(&state, session).await?;
        if let Some(id) = group(&mut db, &album_id).await? {
            return saved_albums::enqueue(&mut db, id, active, operation_id).await;
        }
        if !active {
            return saved_albums::read_state(&mut db, Uuid::nil()).await;
        }
        (
            session.origin.clone(),
            session.user.id,
            session.device,
            session.access.clone(),
        )
    };
    let url = endpoint(
        &origin,
        &format!("v1/catalog/discovery/albums/{album_id}/import"),
    )?;
    let raw: Value =
        send_json_bounded(state.http.post(url).bearer_auth(access.as_str()), 64 * 1024).await?;
    let release: Release =
        serde_json::from_value(raw.clone()).map_err(|_| AuthError::UnexpectedResponse)?;
    let id = release.group_id.ok_or(AuthError::UnexpectedResponse)?;
    if release.id.is_nil()
        || id.is_nil()
        || release.discovery_id.as_deref() != Some(album_id.as_str())
        || release.kind.as_deref() != Some("album")
        || release.title.trim().is_empty()
    {
        return Err(AuthError::UnexpectedResponse);
    }

    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    if session.origin != origin || session.user.id != account || session.device != device {
        return Err(AuthError::AuthSessionExpired);
    }
    let mut db = open_offline_database(&state, session).await?;
    // The full synchronized projection will replace this authenticated
    // metadata-only entry. No track is downloaded or liked by this operation.
    sqlx::query(
        "INSERT OR IGNORE INTO cached_entities(kind,entity_id,version,payload)
         VALUES ('release',?,1,?)",
    )
    .bind(release.id.to_string())
    .bind(json!({"release":raw,"tracks":[]}).to_string())
    .execute(&mut db)
    .await
    .map_err(storage_error)?;
    saved_albums::enqueue(&mut db, id, active, operation_id).await
}
