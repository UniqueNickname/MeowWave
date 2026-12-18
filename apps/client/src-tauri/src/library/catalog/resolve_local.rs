use serde::{Deserialize, Serialize};
use tauri::State;

use super::{
    attach_local_info, open_offline_database, AuthClient, AuthError, CatalogEntry, Recording,
};

pub(crate) use meowwave_native_music::catalog_snapshot::browse::SeedHit;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LocalIntent {
    History,
    Download,
    Like,
    Playlist,
}

#[derive(Deserialize)]
struct Response {
    items: Vec<ResultItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "status")]
enum ResultItem {
    Canonical { recording: Box<Recording> },
    Ambiguous,
    Missing,
    SnapshotUnavailable,
    CatalogOnly,
}

#[tauri::command]
pub(crate) async fn resolve_local_recording(
    state: State<'_, AuthClient>,
    external_id: String,
    intent: LocalIntent,
) -> Result<Recording, AuthError> {
    if external_id.len() != 22 || !external_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(AuthError::ValidationFailed);
    }
    let body = serde_json::json!({"refs":[{"kind":"catalog","namespace":"spotify","external_id":external_id}], "intent":intent});
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let response: Response = session
        .request_json(&state, "v1/catalog/identity/resolve", 128 * 1024, |url| {
            state.http.post(url).json(&body)
        })
        .await?;
    let profile = crate::auth::api::ReadProfile::new(session);
    drop(current);
    let needs_sync = matches!(intent, LocalIntent::Like | LocalIntent::Playlist)
        && matches!(response.items.first(), Some(ResultItem::Canonical { recording }) if recording.like.is_none());
    if needs_sync {
        super::super::sync_snapshot::update_for_profile(
            &state,
            uuid::Uuid::new_v4(),
            Some(&profile),
        )
        .await?;
    }
    let mut current = state.lock_session().await;
    let session = current
        .as_mut()
        .filter(|session| profile.matches(session))
        .ok_or(AuthError::AuthSessionExpired)?;
    match response.items.into_iter().next() {
        Some(ResultItem::Canonical { recording }) => {
            let recording_id = recording.id.to_string();
            let mut entries = [CatalogEntry::from(*recording)];
            if let Ok(mut db) = open_offline_database(&state, session).await {
                let _ = sqlx::query(
                    "INSERT INTO offline_catalog_links VALUES (?,?)
                   ON CONFLICT(external_id) DO UPDATE SET recording_id=excluded.recording_id",
                )
                .bind(&external_id)
                .bind(recording_id)
                .execute(&mut db)
                .await;
                let _ = attach_local_info(&mut db, session.device, &mut entries).await;
            }
            let [CatalogEntry::Recording { recording, .. }] = entries else {
                return Err(AuthError::ValidationFailed);
            };
            Ok(recording)
        }
        Some(ResultItem::Ambiguous) => Err(AuthError::SyncConflict),
        _ => Err(AuthError::ServerUnreachable),
    }
}
