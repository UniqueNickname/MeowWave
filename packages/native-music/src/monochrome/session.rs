//! Monochrome session lifecycle: the internal exchange cache, the client
//! shared session (Turnstile solved on a client and relayed through Server)
//! and the challenge hook used when no session is available yet.
use super::{clean, client, diag, APIV2};
use crate::MusicError;
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(super) static SESSION: Mutex<Option<(String, Instant)>> = Mutex::new(None);
/// Session resolved by a client's Turnstile challenge and shared through
/// Server; it replaces the internal cache until it expires or 401 rejects it.
pub(super) static EXTERNAL: Mutex<Option<(String, Instant)>> = Mutex::new(None);
type ChallengeHook = Box<dyn Fn() -> Result<String, MusicError> + Send + Sync>;
pub(super) static CHALLENGE: Mutex<Option<ChallengeHook>> = Mutex::new(None);

pub fn set_challenge(hook: impl Fn() -> Result<String, MusicError> + Send + Sync + 'static) {
    *CHALLENGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(hook));
}

/// Shares a Monochrome session resolved elsewhere (client Turnstile via
/// Server). `expires_at` is unix milliseconds; an expired pair clears it.
pub fn set_session(session: Option<(String, u64)>) {
    let value = session.and_then(|(token, expires_at)| {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let remaining = expires_at.saturating_sub(now);
        (remaining > 0).then(|| (token, Instant::now() + Duration::from_millis(remaining)))
    });
    *EXTERNAL.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

pub(super) fn cached_session(cache: &Mutex<Option<(String, Instant)>>) -> Option<String> {
    cache
        .lock()
        .ok()
        .and_then(|session| session.clone())
        .filter(|(_, expires)| Instant::now() < *expires)
        .map(|(token, _)| token)
}

/// Session expiry from the apiv2 `expires` field.
fn expiry(expires: Option<&Value>) -> Instant {
    const FALLBACK: Duration = Duration::from_secs(600);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    // shortcut: apiv2 confirmed to return unix seconds; >1e12 guards a future ms switch.
    let millis = match expires.and_then(Value::as_u64) {
        Some(value) if value > 1_000_000_000_000 => value.saturating_sub(now_ms),
        Some(value) => value.saturating_mul(1000).saturating_sub(now_ms),
        None => FALLBACK.as_millis() as u64,
    };
    Instant::now() + Duration::from_millis(millis.max(1_000))
}

pub(super) async fn session() -> Result<String, MusicError> {
    if let Some(token) = cached_session(&SESSION) {
        crate::search_trace::event("monochrome_session", || json!({"source": "local_cache"}));
        return Ok(token);
    }
    if let Some(token) = cached_session(&EXTERNAL) {
        crate::search_trace::event("monochrome_session", || json!({"source": "shared_cache"}));
        return Ok(token);
    }
    let turnstile = match CHALLENGE.lock() {
        Ok(guard) => guard.as_ref().ok_or_else(|| {
            diag::error(
                "session",
                "authentication_required",
                MusicError::ProviderAuthenticationRequired,
            )
        })?()
        .map_err(|error| diag::error("session", "authentication_hook_failed", error))?,
        Err(_) => return Err(diag::failure("session", "authentication_state_failed")),
    };
    // The client overlay may have exchanged the one-time token itself and
    // shared the session; reuse it instead of spending the token twice.
    if let Some(token) = cached_session(&EXTERNAL) {
        return Ok(token);
    }
    let (token, _) = exchange(&turnstile, true).await?;
    Ok(token)
}

/// Exchanges a Turnstile token for a Monochrome session at apiv2 and caches
/// it for local playback.
async fn exchange(turnstile: &str, retain: bool) -> Result<(String, Instant), MusicError> {
    let response = crate::transport::send(
        client()?
            .post(format!("{APIV2}/session"))
            .json(&json!({"token": turnstile})),
    )
    .await
    .map_err(|error| diag::transport("session_exchange", &error))?;
    diag::http("session_exchange", response.status());
    match response.status() {
        StatusCode::OK => {
            let value: Value = response
                .json()
                .await
                .map_err(|_| diag::failure("session_exchange", "invalid_response_json"))?;
            let session = clean(&value["session"], 512)
                .ok_or_else(|| diag::failure("session_exchange", "missing_session"))?;
            let expires = expiry(value.get("expires"));
            if retain {
                *SESSION.lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((session.clone(), expires));
            }
            Ok((session, expires))
        }
        StatusCode::FORBIDDEN => Err(diag::error(
            "session_exchange",
            "authentication_required",
            MusicError::ProviderAuthenticationRequired,
        )),
        _ => Err(diag::failure("session_exchange", "unexpected_http_status")),
    }
}

/// Exchanges a user-provided Turnstile token resolved in the client
/// overlay and returns `(session, expires_unix_millis)` so the client can
/// share the session with Storage through Server without caching it locally.
pub async fn exchange_challenge(turnstile: &str) -> Result<(String, u64), MusicError> {
    let (session, expires) = exchange(turnstile, false).await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let remaining = expires
        .saturating_duration_since(Instant::now())
        .as_millis() as u64;
    Ok((session, now.saturating_add(remaining)))
}
