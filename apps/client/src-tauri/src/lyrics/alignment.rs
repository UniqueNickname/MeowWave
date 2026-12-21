//! Opt-in local alignment. Only the desktop worker reads verified managed audio
//! and durable LRCLIB text. The output is a separate candidate, never an upload.
use serde::{Deserialize, Serialize};
use tauri::{command, State};
use uuid::Uuid;

use super::{service::LyricsService, LyricsQuery};
use crate::auth::AuthClient;

#[cfg(windows)]
mod input;
mod queue;
#[cfg(windows)]
mod runner;
#[cfg(windows)]
mod runner_limits;
#[cfg(windows)]
mod view;
#[cfg(windows)]
mod worker;

#[cfg(windows)]
pub(crate) use worker::start;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Status,
    Enqueue,
    Pause,
    Resume,
    Cancel,
    Retry,
}

#[derive(Deserialize)]
pub struct Request {
    action: Action,
    recording_id: Option<Uuid>,
    query: Option<LyricsQuery>,
}

#[derive(Serialize, Default)]
pub struct Status {
    available: bool,
    configured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<queue::Failure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confidence: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    candidate: Option<serde_json::Value>,
}

#[command]
pub async fn lyrics_alignment(
    auth: State<'_, AuthClient>,
    service: State<'_, LyricsService>,
    request: Request,
) -> Result<Status, &'static str> {
    #[cfg(not(windows))]
    {
        let _ = (auth, service, request);
        Ok(Status::default())
    }
    #[cfg(windows)]
    {
        respond(&auth, &service, request)
            .await
            .map_err(|error| match error {
                queue::QueueError::InvalidInput => "INVALID_INPUT",
                queue::QueueError::Full => "QUEUE_FULL",
                queue::QueueError::NotFound => "NOT_FOUND",
                queue::QueueError::InvalidState => "INVALID_STATE",
                queue::QueueError::StorageUnavailable => "STORAGE_UNAVAILABLE",
            })
    }
}

#[cfg(windows)]
async fn respond(
    auth: &AuthClient,
    service: &LyricsService,
    request: Request,
) -> Result<Status, queue::QueueError> {
    use crate::library::local_profile::LocalProfile;
    use queue::{Failure, QueueError};
    let mut status = Status {
        available: true,
        configured: runner::engine().is_some(),
        ..Status::default()
    };
    let (Some(recording), Some(query)) = (request.recording_id, request.query) else {
        return Ok(status);
    };
    let mut profile = LocalProfile::open(auth, None)
        .await
        .map_err(|_| QueueError::StorageUnavailable)?;
    let input = match input::load(&mut profile, service, recording, &query).await {
        Ok(input) => input,
        Err(failure) => {
            status.error = Some(failure);
            return Ok(status);
        }
    };
    let previous = queue::status(&mut profile.database, &input.job).await?;
    let active = match request.action {
        Action::Status => previous,
        Action::Enqueue if !status.configured => {
            status.error = Some(Failure::ModelUnavailable);
            return Ok(status);
        }
        Action::Enqueue => Some(queue::enqueue(&mut profile.database, &input.job).await?),
        action => {
            let id = previous.ok_or(QueueError::NotFound)?.id;
            let action = match action {
                Action::Pause => queue::Action::Pause,
                Action::Resume => queue::Action::Resume,
                Action::Cancel => queue::Action::Cancel,
                Action::Retry => queue::Action::Retry,
                _ => return Err(QueueError::InvalidState),
            };
            Some(queue::control(&mut profile.database, id, action).await?)
        }
    };
    if let Some(job) = active {
        status.state = Some(match job.state {
            queue::State::Queued => "queued",
            queue::State::Running => "running",
            queue::State::Paused => "paused",
            queue::State::Ready => "completed",
            queue::State::Failed => "failed",
            queue::State::Cancelled => "cancelled",
        });
        status.coverage = job.coverage;
        status.confidence = job.confidence;
        status.error = job.error;
    }
    if status.state == Some("completed") {
        status.candidate = queue::candidate(&mut profile.database, &input.job)
            .await?
            .as_ref()
            .and_then(|result| view::candidate(&input, result));
    } else if !status.configured && status.error.is_none() {
        status.error = Some(Failure::ModelUnavailable);
    }
    Ok(status)
}

/// Only an already accepted, exact locally derived candidate may be edited.
/// This probe neither launches alignment nor requires an installed model.
#[cfg(windows)]
pub(super) async fn editable_original(
    profile: &mut crate::library::local_profile::LocalProfile<'_>,
    service: &LyricsService,
    recording: Uuid,
    query: &LyricsQuery,
    exact_id: &str,
) -> Option<super::LyricsText> {
    let input = input::load(profile, service, recording, query).await.ok()?;
    let result = queue::candidate(&mut profile.database, &input.job)
        .await
        .ok()??;
    let mut candidate = view::candidate(&input, &result)?;
    if candidate.get("id").and_then(serde_json::Value::as_str) != Some(exact_id) {
        return None;
    }
    serde_json::from_value(candidate.get_mut("text")?.take()).ok()
}
