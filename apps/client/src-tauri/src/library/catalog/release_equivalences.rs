//! Narrow native admin bridge for the explicit artist release workflow.
use serde::Deserialize;
use serde_json::Value;
use tauri::State;
use uuid::Uuid;

use super::{AuthClient, AuthError};
use crate::auth::{Role, Status};

const LIMIT: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ReleaseEquivalenceRequest {
    Preview {
        artist_id: Uuid,
        release_ids: [String; 2],
    },
    Confirm {
        artist_id: Uuid,
        release_ids: [String; 2],
        retained_title_release_id: String,
        expected_revision: u64,
        preview_fingerprint: String,
        request_id: Uuid,
    },
}

fn pair_valid(ids: &[String; 2]) -> bool {
    ids[0] != ids[1]
        && ids.iter().all(|id| {
            !id.is_empty()
                && id.len() <= 256
                && !id.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        })
}

#[tauri::command]
pub(crate) async fn catalog_release_equivalence(
    state: State<'_, AuthClient>,
    request: ReleaseEquivalenceRequest,
) -> Result<Value, AuthError> {
    let (artist, path, body, key) = match request {
        ReleaseEquivalenceRequest::Preview {
            artist_id,
            release_ids,
        } if pair_valid(&release_ids) => (
            artist_id,
            format!("v1/admin/artist-release-equivalences/{artist_id}/preview"),
            serde_json::json!({ "release_ids": release_ids }),
            None,
        ),
        ReleaseEquivalenceRequest::Confirm {
            artist_id,
            release_ids,
            retained_title_release_id,
            expected_revision,
            preview_fingerprint,
            request_id,
        } if pair_valid(&release_ids)
            && release_ids.contains(&retained_title_release_id)
            && (1..=256).contains(&preview_fingerprint.len())
            && !preview_fingerprint.chars().any(char::is_control)
            && !request_id.is_nil() =>
        {
            (
                artist_id,
                format!("v1/admin/artist-release-equivalences/{artist_id}"),
                serde_json::json!({
                    "release_ids": release_ids,
                    "retained_title_release_id": retained_title_release_id,
                    "expected_revision": expected_revision,
                    "preview_fingerprint": preview_fingerprint,
                }),
                Some(request_id),
            )
        }
        _ => return Err(AuthError::ValidationFailed),
    };
    if artist.is_nil() {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if !matches!(session.user.role, Role::Admin) || !matches!(session.user.status, Status::Active) {
        return Err(AuthError::AuthForbidden);
    }
    session
        .request_json(&state, &path, LIMIT, |url| {
            let request = state.http.post(url).json(&body);
            if let Some(key) = key {
                request.header("Idempotency-Key", key.to_string())
            } else {
                request
            }
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_exact_duplicates_empty_ids_and_control_bytes() {
        assert!(pair_valid(&["1123".into(), "mc-a-334".into()]));
        assert!(!pair_valid(&["1123".into(), "1123".into()]));
        assert!(!pair_valid(&["".into(), "mc-a-334".into()]));
        assert!(!pair_valid(&["1123".into(), "mc-a-3\n34".into()]));
    }
}
