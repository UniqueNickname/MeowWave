use std::{
    collections::BTreeMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use meowwave_native_music::{
    provider_registry::{
        central::SourceOperation,
        diagnostics::{observe_endpoint_check, observed_domains},
        policy::DeviceSourcePolicies,
        REGISTRY,
    },
    MusicError, MusicProvider,
};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};
use crate::{auth::AuthClient, music::provider_policy};

const COOLDOWN: Duration = Duration::from_secs(15);
static PROBE_LANE: Semaphore = Semaphore::const_new(1);
static STATE: LazyLock<Mutex<Diagnostics>> = LazyLock::new(|| Mutex::new(Diagnostics::default()));

#[derive(Default)]
struct Diagnostics {
    profile: Option<Uuid>,
    checks: BTreeMap<MusicProvider, CheckResult>,
    search_errors: BTreeMap<MusicProvider, MusicError>,
    last_start: Option<Instant>,
}

impl Diagnostics {
    fn select(&mut self, token: Uuid) {
        if self.profile != Some(token) {
            self.profile = Some(token);
            self.checks.clear();
            self.search_errors.clear();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Reachability {
    Reachable,
    AccessDenied,
    RateLimited,
    HttpError,
    Timeout,
    NetworkError,
}

#[derive(Clone, Copy, Serialize)]
struct CheckResult {
    state: Reachability,
    checked_at_unix_seconds: u64,
}

pub(super) fn token(scope: &ProfileScope) -> Uuid {
    let scope_id = Uuid::new_v5(
        &Uuid::NAMESPACE_OID,
        scope.path.as_os_str().as_encoded_bytes(),
    );
    Uuid::new_v5(&scope_id, scope.device.as_bytes())
}

pub(in crate::music) fn register_profile(scope: &ProfileScope) {
    super::statistics::select(scope);
    if let Ok(mut state) = STATE.lock() {
        state.select(token(scope));
    }
}

pub(in crate::music) fn note_search_error(
    scope: &ProfileScope,
    provider: MusicProvider,
    error: MusicError,
) {
    if let Ok(mut state) = STATE.lock() {
        if state.profile == Some(token(scope)) {
            state.search_errors.insert(provider, error);
        }
    }
}

async fn checked_scope(
    auth: &AuthClient,
    expected: Option<&str>,
) -> Result<ProfileScope, &'static str> {
    let scope = profile_scope(auth)
        .await
        .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
    if expected.is_some_and(|expected| Uuid::parse_str(expected).ok() != Some(token(&scope))) {
        return Err("SOURCE_SETTINGS_PROFILE");
    }
    Ok(scope)
}

pub(super) async fn automatic(
    auth: &AuthClient,
    operation: SourceOperation,
) -> Result<Value, &'static str> {
    let scope = checked_scope(auth, None).await?;
    let policy = provider_policy::effective_all(auth, &scope).await;
    let selected = match operation {
        SourceOperation::Playback => &policy.playback,
        SourceOperation::Download => &policy.download,
        _ => return Err("SOURCE_SETTINGS_UNSUPPORTED"),
    };
    let skipped: BTreeMap<_, _> = REGISTRY
        .iter()
        .filter_map(|row| row.source)
        .filter_map(|id| {
            selected
                .search_skip(id, operation)
                .map(|reason| (id, reason))
        })
        .collect();
    Ok(json!({"policy": policy, "skipped": skipped}))
}

pub(super) async fn read(auth: &AuthClient) -> Result<Value, &'static str> {
    let scope = checked_scope(auth, None).await?;
    let (policy, invalid) = provider_policy::read_status(&scope).await;
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
    super::statistics::select(&scope);
    let id = token(&scope);
    let mut state = STATE.lock().map_err(|_| "SOURCE_SETTINGS_IO")?;
    state.select(id);
    let mut registry: Vec<_> = REGISTRY.iter().collect();
    registry.sort_by_key(|provider| {
        meowwave_native_music::provider_registry::CATALOG_INITIAL_SEARCH
            .iter()
            .position(|surface| Some(surface.source()) == provider.source)
            .unwrap_or(usize::MAX)
    });
    let providers: Vec<_> = registry
        .into_iter()
        .map(|provider| {
            let source = provider.source;
            json!({
                "definition": provider,
                "check_supported": provider.check_host.is_some(),
                "last_check": source.and_then(|source| state.checks.get(&source)),
                "last_search_error": source.and_then(|source| state.search_errors.get(&source)),
            })
        })
        .collect();
    Ok(json!({
        "scope_token": id,
        "policy": policy,
        "invalid_policy": invalid,
        "providers": providers,
        "observed_domains": observed_domains(),
    }))
}

pub(super) async fn statistics(auth: &AuthClient, expected: &str) -> Result<Value, &'static str> {
    let scope = checked_scope(auth, Some(expected)).await?;
    let mut database = crate::library::profile_db::open_database(&scope.path)
        .await
        .map_err(|_| "SOURCE_SETTINGS_IO")?;
    super::statistics::snapshot(auth, &mut database, &scope).await
}

pub(super) async fn save(
    auth: &AuthClient,
    expected: &str,
    policy: DeviceSourcePolicies,
) -> Result<Value, &'static str> {
    let scope = checked_scope(auth, Some(expected)).await?;
    {
        let _lease = hold_profile_scope(auth, &scope)
            .await
            .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
        provider_policy::save(&scope, policy).await?;
    }
    let snapshot = read(auth).await?;
    if snapshot["scope_token"] != token(&scope).to_string() {
        return Err("SOURCE_SETTINGS_PROFILE");
    }
    Ok(snapshot)
}

fn classify(status: reqwest::StatusCode) -> Reachability {
    match status.as_u16() {
        401 | 403 => Reachability::AccessDenied,
        429 => Reachability::RateLimited,
        200..=399 => Reachability::Reachable,
        _ => Reachability::HttpError,
    }
}

fn check_host(
    provider: MusicProvider,
    policy: &DeviceSourcePolicies,
) -> Result<&'static str, &'static str> {
    if !policy.playback.enabled(provider) && !policy.download.enabled(provider) {
        return Err("SOURCE_SETTINGS_DISABLED");
    }
    provider
        .definition()
        .check_host
        .ok_or("SOURCE_SETTINGS_UNSUPPORTED")
}

pub(super) async fn probe(
    auth: &AuthClient,
    expected: &str,
    provider: MusicProvider,
) -> Result<Value, &'static str> {
    let scope = checked_scope(auth, Some(expected)).await?;
    let policy = provider_policy::effective_all(auth, &scope).await;
    let started = Instant::now();
    let operation = uuid::Uuid::new_v4();
    let host = match check_host(provider, &policy) {
        Ok(host) => host,
        Err(error) => {
            super::statistics::record(
                &scope,
                operation,
                provider,
                super::statistics::Operation::Check,
                if error == "SOURCE_SETTINGS_DISABLED" {
                    super::statistics::Outcome::Disabled
                } else {
                    super::statistics::Outcome::Unsupported
                },
                started,
            );
            return Err(error);
        }
    };
    let _single = PROBE_LANE
        .try_acquire()
        .map_err(|_| "SOURCE_SETTINGS_COOLDOWN")?;
    let id = token(&scope);
    {
        let _lease = hold_profile_scope(auth, &scope)
            .await
            .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
        let mut state = STATE.lock().map_err(|_| "SOURCE_SETTINGS_IO")?;
        if state
            .last_start
            .is_some_and(|time| time.elapsed() < COOLDOWN)
        {
            return Err("SOURCE_SETTINGS_COOLDOWN");
        }
        state.select(id);
        state.last_start = Some(Instant::now());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "SOURCE_SETTINGS_IO")?;
    let state = match client.head(format!("https://{host}/")).send().await {
        Ok(response) => {
            observe_endpoint_check(provider, host);
            classify(response.status())
        }
        Err(error) if error.is_timeout() => Reachability::Timeout,
        Err(_) => Reachability::NetworkError,
    };
    let result = CheckResult {
        state,
        checked_at_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
    };
    {
        let _lease = hold_profile_scope(auth, &scope)
            .await
            .map_err(|_| "SOURCE_SETTINGS_PROFILE")?;
        let mut state = STATE.lock().map_err(|_| "SOURCE_SETTINGS_IO")?;
        state.select(id);
        state.checks.insert(provider, result);
        use super::statistics::{record, Operation, Outcome};
        record(
            &scope,
            operation,
            provider,
            Operation::Check,
            match result.state {
                Reachability::Reachable => Outcome::Success,
                Reachability::Timeout => Outcome::Timeout,
                Reachability::RateLimited => Outcome::RateLimited,
                Reachability::AccessDenied => Outcome::Authentication,
                _ => Outcome::Unavailable,
            },
            started,
        );
    }
    let snapshot = read(auth).await?;
    if snapshot["scope_token"] != id.to_string() {
        return Err("SOURCE_SETTINGS_PROFILE");
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_checks_are_rejected_and_probe_status_contains_no_target_data() {
        let disabled = DeviceSourcePolicies::unavailable();
        assert_eq!(
            check_host(MusicProvider::Youtube, &disabled),
            Err("SOURCE_SETTINGS_DISABLED")
        );
        assert_eq!(
            check_host(MusicProvider::Youtube, &DeviceSourcePolicies::default()),
            Ok("www.youtube.com")
        );
        assert_eq!(
            classify(reqwest::StatusCode::FORBIDDEN),
            Reachability::AccessDenied
        );
        let serialized = serde_json::to_string(&CheckResult {
            state: Reachability::Timeout,
            checked_at_unix_seconds: 42,
        })
        .unwrap();
        assert_eq!(
            serialized,
            r#"{"state":"timeout","checked_at_unix_seconds":42}"#
        );
    }

    #[test]
    fn switching_profiles_never_reuses_prior_errors_or_resets_global_cooldown() {
        let mut state = Diagnostics::default();
        state.select(Uuid::new_v4());
        state
            .search_errors
            .insert(MusicProvider::Youtube, MusicError::ProviderTimeout);
        state.last_start = Some(Instant::now());
        state.select(Uuid::new_v4());
        assert!(state.search_errors.is_empty());
        assert!(state.checks.is_empty());
        assert!(state.last_start.is_some());
    }
}
