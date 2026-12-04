use reqwest::RequestBuilder;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::{api::send_json_bounded, endpoint, AuthClient, AuthError};

const RESPONSE_LIMIT: usize = 160 * 1024;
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

#[tauri::command]
pub(crate) async fn playlist_page(
    state: State<'_, AuthClient>,
    cursor: Option<String>,
) -> Result<PlaylistPage, AuthError> {
    if cursor.as_ref().is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    request(&state, |mut url| {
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
    request(&state, |url| {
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
    make_request: impl Fn(reqwest::Url) -> RequestBuilder,
) -> Result<T, AuthError> {
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let url = endpoint(&session.origin, PATH)?;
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
