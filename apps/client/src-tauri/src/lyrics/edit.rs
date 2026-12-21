//! Profile-local user edits. Shared Storage remains the immutable original lane.
use serde::{Deserialize, Serialize};
use tauri::{command, State};
use uuid::Uuid;

use super::{service::LyricsService, LyricsQuery};
use crate::auth::AuthClient;

#[cfg(windows)]
mod authority;
mod ledger;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Status,
    Shift,
    Reset,
    Save,
    Rollback,
}

#[derive(Deserialize)]
pub struct Request {
    action: Action,
    recording_id: Uuid,
    query: LyricsQuery,
    variant_id: String,
    expected_revision: Option<u64>,
    delta_ms: Option<i32>,
    lines: Option<Vec<String>>,
}

#[derive(Serialize, Default)]
pub struct Response {
    eligible: bool,
    revision: u64,
    offset_ms: i32,
    locked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sync: Option<&'static str>,
}

#[command]
pub async fn lyrics_edit(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    request: Request,
) -> Result<Response, &'static str> {
    #[cfg(not(windows))]
    {
        let _ = (auth, service, request);
        Ok(Response::default())
    }
    #[cfg(windows)]
    {
        respond(&auth, &service, request).await
    }
}

#[cfg(windows)]
async fn respond(
    auth: &AuthClient,
    service: &LyricsService,
    request: Request,
) -> Result<Response, &'static str> {
    let Some((mut profile, scope)) = authority::resolve(
        auth,
        service,
        request.recording_id,
        &request.query,
        &request.variant_id,
    )
    .await?
    else {
        return Ok(Response::default());
    };
    let result = match request.action {
        Action::Status => ledger::read(&mut profile.database, &scope).await,
        operation => {
            let expected = request.expected_revision.ok_or("INVALID_INPUT")?;
            let operation = match operation {
                Action::Shift => ledger::Action::Shift(request.delta_ms.ok_or("INVALID_INPUT")?),
                Action::Reset => ledger::Action::Reset,
                Action::Save => ledger::Action::Save(request.lines.ok_or("INVALID_INPUT")?),
                Action::Rollback => ledger::Action::Rollback,
                Action::Status => unreachable!("status handled above"),
            };
            ledger::commit(&mut profile.database, &scope, expected, operation).await
        }
    }
    .map_err(|error| match error {
        ledger::EditError::InvalidInput => "INVALID_INPUT",
        ledger::EditError::Conflict => "REVISION_CONFLICT",
        ledger::EditError::Corrupt => "EDIT_CORRUPT",
        ledger::EditError::StorageUnavailable => "STORAGE_UNAVAILABLE",
    })?;
    Ok(Response {
        eligible: true,
        revision: result.revision,
        offset_ms: result.offset_ms,
        locked: result.locked,
        lines: result.lines,
        sync: Some("local"),
    })
}
