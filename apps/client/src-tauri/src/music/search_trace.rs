//! IPC boundary for opt-in, profile-scoped diagnostics.
use crate::library::local_profile::{profile_scope, ProfileScope};
use meowwave_native_music::search_trace::{self, SearchTrace};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::State;

use crate::auth::AuthClient;

use super::{MusicError, MusicProvider};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TraceTrack {
    title: String,
    artist: String,
    duration_ms: Option<u64>,
}

impl TraceTrack {
    pub(crate) fn new(title: &str, artist: &str, duration_ms: Option<u64>) -> Self {
        Self {
            title: title.to_owned(),
            artist: artist.to_owned(),
            duration_ms,
        }
    }

    pub(crate) fn trace(&self, scope: &ProfileScope) -> Option<SearchTrace> {
        SearchTrace::new(&scope.path, &self.title, &self.artist, self.duration_ms)
    }
}

pub(super) async fn for_request(
    auth: &AuthClient,
    track: Option<&TraceTrack>,
) -> Option<SearchTrace> {
    let track = track.filter(|_| search_trace::enabled())?;
    let scope = profile_scope(auth).await.ok()?;
    track.trace(&scope)
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "stage", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum TraceEvent {
    Started,
    ProviderSearchSkipped {
        provider: MusicProvider,
        operation: meowwave_native_music::provider_registry::central::SourceOperation,
        reason: meowwave_native_music::provider_registry::policy::SkipReason,
    },
    Hint {
        found: bool,
    },
    CandidateAttempt {
        provider: MusicProvider,
        external_id: String,
    },
    CandidateOutcome {
        provider: MusicProvider,
        external_id: String,
        accepted: bool,
        error_code: Option<String>,
    },
    DuplicateCandidate {
        provider: MusicProvider,
        external_id: String,
    },
    Aliases {
        count: u32,
    },
    AlbumReferenceUnavailable,
    AlbumAlignment {
        matched: bool,
        reference_count: u32,
        candidate_count: u32,
    },
    Finished {
        accepted: bool,
        canceled: bool,
    },
}

impl TraceEvent {
    fn safe(&self) -> bool {
        match self {
            Self::CandidateAttempt {
                provider,
                external_id,
            }
            | Self::DuplicateCandidate {
                provider,
                external_id,
            } => provider.valid_id(external_id),
            Self::CandidateOutcome {
                provider,
                external_id,
                error_code,
                ..
            } => {
                provider.valid_id(external_id)
                    && error_code.as_ref().is_none_or(|code| {
                        (1..=64).contains(&code.len())
                            && code.bytes().all(|byte| {
                                byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                            })
                    })
            }
            _ => true,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct TraceSetting {
    enabled: bool,
}

#[tauri::command]
pub(crate) async fn music_search_trace(
    auth: State<'_, AuthClient>,
    track: Option<TraceTrack>,
    event: Option<TraceEvent>,
) -> Result<TraceSetting, MusicError> {
    let enabled = search_trace::enabled();
    if enabled {
        if let Some(event) = event.filter(TraceEvent::safe) {
            if let Some(trace) = for_request(&auth, track.as_ref()).await {
                if let TraceEvent::ProviderSearchSkipped {
                    provider,
                    operation,
                    reason,
                } = event
                {
                    trace.record(
                        "provider_search_skipped",
                        json!({
                            "provider": provider, "operation": operation, "reason": reason,
                        }),
                    );
                } else {
                    trace.record("discovery_flow", json!(event));
                }
            }
        }
    }
    Ok(TraceSetting { enabled })
}
