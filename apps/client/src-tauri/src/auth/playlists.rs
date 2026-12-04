use reqwest::RequestBuilder;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::catalog::Recording;
use super::{api::send_json_bounded, endpoint, AuthClient, AuthError};

const RESPONSE_LIMIT: usize = 512 * 1024;
const PATH: &str = "v1/me/playlists";

#[derive(Deserialize, Serialize)]
pub(crate) struct Playlist {
    id: Uuid,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    revision: i64,
    item_count: u64,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PlaylistPage {
    items: Vec<Playlist>,
    next_cursor: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistInput {
    id: Uuid,
    title: String,
}

#[derive(Deserialize, Serialize)]
struct PlaylistItem {
    id: Uuid,
    recording_id: Uuid,
    position: u64,
    recording: Option<Recording>,
}

#[derive(Deserialize, Serialize)]
struct ItemsPage {
    items: Vec<PlaylistItem>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct PlaylistContents {
    playlist: Playlist,
    #[serde(flatten)]
    page: ItemsPage,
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
) -> Result<PlaylistContents, AuthError> {
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let path = format!("{PATH}/{playlist_id}");
    let playlist: Playlist = request(&state, &path, |url| state.http.get(url)).await?;
    let version = version.unwrap_or(playlist.revision);
    let page = request(&state, &format!("{path}/items"), |mut url| {
        url.query_pairs_mut()
            .append_pair("version", &version.to_string())
            .append_pair("limit", "10");
        if let Some(cursor) = &cursor {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        state.http.get(url)
    })
    .await?;
    Ok(PlaylistContents { playlist, page })
}

#[tauri::command]
pub(crate) async fn playlist_insert(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    input: PlaylistInsert,
) -> Result<Playlist, AuthError> {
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
pub(crate) async fn playlist_remove(
    state: State<'_, AuthClient>,
    playlist_id: Uuid,
    operation_id: Uuid,
    item_id: Uuid,
    base_version: i64,
) -> Result<Playlist, AuthError> {
    request(&state, &format!("{PATH}/{playlist_id}/items"), |url| {
        state
            .http
            .post(url)
            .header("Idempotency-Key", operation_id.to_string())
            .json(&serde_json::json!({
                "action": "remove",
                "item_id": item_id,
                "base_version": base_version,
            }))
    })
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
) -> Result<Playlist, AuthError> {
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
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    request(&state, PATH, |mut url| {
        url.query_pairs_mut().append_pair("limit", "10");
        if let Some(cursor) = &cursor {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        state.http.get(url)
    })
    .await
}

#[tauri::command]
pub(crate) async fn playlist_create(
    state: State<'_, AuthClient>,
    input: PlaylistInput,
    operation_id: Uuid,
) -> Result<Playlist, AuthError> {
    if input.title.trim().is_empty()
        || input.title.chars().count() > 200
        || input.title.chars().any(char::is_control)
    {
        return Err(AuthError::ValidationFailed);
    }
    request(&state, PATH, |url| {
        state
            .http
            .post(url)
            .header("Idempotency-Key", operation_id.to_string())
            .json(&input)
    })
    .await
}

async fn request<T: DeserializeOwned>(
    state: &AuthClient,
    path: &str,
    make_request: impl Fn(reqwest::Url) -> RequestBuilder,
) -> Result<T, AuthError> {
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let url = endpoint(&session.origin, path)?;
    let initial = make_request(url.clone()).bearer_auth(session.access.as_str());
    match send_json_bounded(initial, RESPONSE_LIMIT).await {
        Err(AuthError::AuthSessionExpired) => {
            session.rotate(&state.http, &state.data_root).await?;
            let retry = make_request(url).bearer_auth(session.access.as_str());
            send_json_bounded(retry, RESPONSE_LIMIT).await
        }
        result => result,
    }
}
