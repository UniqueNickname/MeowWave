use super::{matching_session, AuthClient, AuthError};
use crate::library::{
    local_profile::{hold_profile_scope, profile_scope},
    profile_db::open_database,
};
use serde_json::{json, Value};
use tauri::State;

#[tauri::command]
pub(crate) async fn ambient_background_queue(
    state: State<'_, AuthClient>,
) -> Result<Value, AuthError> {
    let scope = profile_scope(&state).await?;
    let remote: Result<Value, AuthError> = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, &state, &scope)?;
        session
            .request_json(
                &state,
                "v1/storage/background-artwork/queue",
                65_536,
                |url| state.http.get(url),
            )
            .await
    };
    let mut db = open_database(&scope.path).await?;
    let _lease = hold_profile_scope(&state, &scope).await?;
    // Local requests belong to this profile only. Server counts are kept
    // separate because a local intent can already be in the shared queue.
    let local: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT i.recording_id,a.title,COUNT(*) OVER() FROM background_artwork_download_intents i
         JOIN managed_audio a ON a.recording_id=i.recording_id AND a.asset_id=i.asset_id
         ORDER BY i.next_attempt,i.recording_id LIMIT 100",
    )
    .fetch_all(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let local_total = local.first().map(|row| row.2).unwrap_or_default();
    let local_items: Vec<_> = local
        .into_iter()
        .map(|(id, title, _)| json!({"recording_id":id,"title":title}))
        .collect();
    Ok(json!({"server":remote.ok(),"local_total":local_total,"local_items":local_items}))
}
