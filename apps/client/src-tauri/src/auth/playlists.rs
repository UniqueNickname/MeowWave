use reqwest::RequestBuilder;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::catalog::Recording;
use super::{AuthClient, AuthError};

mod cache;
pub(crate) mod outbox;

const RESPONSE_LIMIT: usize = 512 * 1024;
const PATH: &str = "v1/me/playlists";
const PAGE_SIZE: i64 = 10;

#[derive(Deserialize, Serialize)]
pub(crate) struct Playlist {
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover: Option<String>,
    #[serde(skip_serializing_if = "no_cover_tracks")]
    cover_tracks: Option<Vec<Uuid>>,
    revision: i64,
    item_count: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pending_removals: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pending_insertions: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    creation_status: Option<PlaylistSyncStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata_status: Option<PlaylistSyncStatus>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum PlaylistSyncStatus {
    Pending,
    Conflict,
}

fn no_cover_tracks(value: &Option<Vec<Uuid>>) -> bool {
    value.as_ref().is_none_or(Vec::is_empty)
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PlaylistPage {
    items: Vec<Playlist>,
    next_cursor: Option<String>,
    #[serde(default)]
    cached: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistInput {
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct PlaylistItem {
    pub(super) id: Uuid,
    pub(super) recording_id: Uuid,
    pub(super) position: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    added_at: Option<i64>,
    recording: Option<Recording>,
    #[serde(default, skip_serializing_if = "is_false")]
    pending_insertion: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Deserialize, Serialize)]
pub(super) struct ItemsPage {
    pub(super) items: Vec<PlaylistItem>,
    pub(super) next_cursor: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct PlaylistContents {
    playlist: Playlist,
    #[serde(flatten)]
    page: ItemsPage,
    cached: bool,
    #[serde(skip_serializing_if = "is_false")]
    pending_moves: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistInsert {
    action: InsertAction,
    item_id: Uuid,
    recording_id: Uuid,
    base_version: i64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum InsertAction {
    Insert,
}

#[tauri::command]
pub(crate) async fn playlist_items(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    version: Option<i64>,
    cursor: Option<String>,
    local_only: Option<bool>,
) -> Result<PlaylistContents, AuthError> {
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if local_only == Some(true) || cache::is_local(cursor.as_deref()) {
        return cache::items(&state, session, playlist_id, version, cursor.as_deref()).await;
    }
    if cursor.is_none() {
        if let Some(page) = cache::pending_items(&state, session, playlist_id, version).await? {
            return Ok(page);
        }
    }
    let mut profile = super::api::ReadProfile::new(session);
    drop(current);
    let online = read_items(
        &state,
        &mut profile,
        playlist_id,
        version,
        cursor.as_deref(),
    )
    .await;
    let current = state.session.lock().await;
    let session = current
        .as_ref()
        .filter(|session| profile.matches(session))
        .ok_or(AuthError::AuthSessionExpired)?;
    if cursor.is_none() && cache::can_fallback(&online) {
        return cache::items(&state, session, playlist_id, version, None).await;
    }
    online
}

async fn read_items(
    state: &AuthClient,
    profile: &mut super::api::ReadProfile,
    playlist_id: Uuid,
    version: Option<i64>,
    cursor: Option<&str>,
) -> Result<PlaylistContents, AuthError> {
    let path = format!("{PATH}/{playlist_id}");
    let playlist: Playlist = profile
        .request(state, &path, RESPONSE_LIMIT, |url| state.http.get(url))
        .await?;
    let version = version.unwrap_or(playlist.revision);
    let page = profile
        .request(
            state,
            &format!("{PATH}/{playlist_id}/items"),
            RESPONSE_LIMIT,
            |mut url| {
                url.query_pairs_mut()
                    .append_pair("version", &version.to_string())
                    .append_pair("limit", "50");
                if let Some(cursor) = cursor {
                    url.query_pairs_mut().append_pair("cursor", cursor);
                }
                state.http.get(url)
            },
        )
        .await?;
    Ok(PlaylistContents {
        playlist,
        page,
        cached: false,
        pending_moves: false,
    })
}

pub(super) async fn read_versioned_items(
    state: &AuthClient,
    session: &mut super::Session,
    playlist_id: Uuid,
    version: i64,
    cursor: Option<&str>,
    limit: i64,
) -> Result<ItemsPage, AuthError> {
    session
        .request_sync_json(
            state,
            &format!("{PATH}/{playlist_id}/items"),
            RESPONSE_LIMIT,
            |mut url| {
                url.query_pairs_mut()
                    .append_pair("version", &version.to_string())
                    .append_pair("limit", &limit.to_string());
                if let Some(cursor) = cursor {
                    url.query_pairs_mut().append_pair("cursor", cursor);
                }
                state.http.get(url)
            },
        )
        .await
}

#[tauri::command]
pub(crate) async fn playlist_insert(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    input: PlaylistInsert,
    cached: Option<bool>,
) -> Result<Playlist, AuthError> {
    if cached == Some(true) {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        return outbox::insert(&state, session, playlist_id, operation_id, input).await;
    }
    request(&state, &format!("{PATH}/{playlist_id}/items"), |url| {
        state
            .http
            .post(url)
            .header("Idempotency-Key", operation_id.to_string())
            .json(&input)
    })
    .await
}

#[tauri::command]
pub(crate) async fn playlist_rename(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
    title: Option<String>,
    description: Option<String>,
    cover: Option<String>,
) -> Result<Playlist, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    outbox::edit_metadata(
        &state,
        session,
        playlist_id,
        operation_id,
        base_version,
        outbox::MetadataPatch {
            title,
            description,
            cover,
        },
    )
    .await
}

#[tauri::command]
pub(crate) async fn playlist_delete(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    base_version: i64,
) -> Result<(), AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    outbox::delete(&state, session, playlist_id, operation_id, base_version).await
}

#[tauri::command]
pub(crate) async fn playlist_remove(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
    cached: Option<bool>,
) -> Result<Playlist, AuthError> {
    if cached == Some(true) {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        return outbox::remove(
            &state,
            session,
            playlist_id,
            operation_id,
            item_id,
            base_version,
        )
        .await;
    }
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    send_remove(
        &state,
        session,
        playlist_id,
        operation_id,
        item_id,
        base_version,
    )
    .await
    .map_err(AuthError::without_retry_after)
}

async fn send_remove(
    state: &AuthClient,
    session: &mut super::Session,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    session
        .request_sync_json(
            state,
            &format!("{PATH}/{playlist_id}/items"),
            RESPONSE_LIMIT,
            |url| {
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", operation_id.to_string())
                    .json(&serde_json::json!({
                        "action": "remove",
                        "item_id": item_id,
                        "base_version": base_version,
                    }))
            },
        )
        .await
}

#[tauri::command]
pub(crate) async fn playlist_move(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    after_item_id: Option<Uuid>,
    base_version: i64,
    cached: Option<bool>,
) -> Result<Playlist, AuthError> {
    if cached == Some(true) {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        return outbox::move_item(
            &state,
            session,
            playlist_id,
            operation_id,
            item_id,
            after_item_id,
            base_version,
        )
        .await;
    }
    let mut input = serde_json::json!({
        "action": "move",
        "item_id": item_id,
        "base_version": base_version,
    });
    if let Some(after_item_id) = after_item_id {
        input["after_item_id"] = serde_json::json!(after_item_id);
    }
    request(&state, &format!("{PATH}/{playlist_id}/items"), |url| {
        state
            .http
            .post(url)
            .header("Idempotency-Key", operation_id.to_string())
            .json(&input)
    })
    .await
}

#[tauri::command]
pub(crate) async fn playlist_page(
    state: State<'_, AuthClient>,
    cursor: Option<String>,
) -> Result<PlaylistPage, AuthError> {
    read_playlist_page(&state, cursor).await
}

pub(super) async fn read_playlist_page(
    state: &AuthClient,
    cursor: Option<String>,
) -> Result<PlaylistPage, AuthError> {
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if cache::is_local(cursor.as_deref()) {
        return cache::list(state, session, cursor.as_deref()).await;
    }
    if cursor.is_none() {
        if let Some(page) = cache::pending_list(state, session).await? {
            return Ok(page);
        }
    }
    let mut profile = super::api::ReadProfile::new(session);
    drop(current);
    let online = profile
        .request(state, PATH, RESPONSE_LIMIT, |mut url| {
            url.query_pairs_mut()
                .append_pair("limit", &PAGE_SIZE.to_string());
            if let Some(cursor) = &cursor {
                url.query_pairs_mut().append_pair("cursor", cursor);
            }
            state.http.get(url)
        })
        .await;
    let current = state.session.lock().await;
    let session = current
        .as_ref()
        .filter(|session| profile.matches(session))
        .ok_or(AuthError::AuthSessionExpired)?;
    if cursor.is_none() && cache::can_fallback(&online) {
        return cache::list(state, session, None).await;
    }
    online
}

#[tauri::command]
pub(crate) async fn playlist_create(
    state: State<'_, AuthClient>,
    input: PlaylistInput,
    operation_id: Uuid,
    cached: Option<bool>,
) -> Result<Playlist, AuthError> {
    create_playlist(&state, input, operation_id, cached.unwrap_or(false)).await
}

pub(super) async fn create_playlist(
    state: &AuthClient,
    input: PlaylistInput,
    operation_id: Uuid,
    cached: bool,
) -> Result<Playlist, AuthError> {
    if input.title.trim().is_empty()
        || input.title.chars().count() > 200
        || input.title.chars().any(char::is_control)
        || input
            .description
            .as_ref()
            .is_some_and(|text| text.chars().count() > 2000)
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if !cached {
        let online = session
            .request_json(state, PATH, RESPONSE_LIMIT, |url| {
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", operation_id.to_string())
                    .json(&input)
            })
            .await;
        if !cache::can_fallback(&online) || !session.can_read_offline() {
            return online;
        }
    }
    outbox::create(state, session, input, operation_id).await
}

async fn request<T: DeserializeOwned>(
    state: &AuthClient,
    path: &str,
    make_request: impl Fn(reqwest::Url) -> RequestBuilder,
) -> Result<T, AuthError> {
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(state, path, RESPONSE_LIMIT, make_request)
        .await
}
