//! In-process final-response host observations, not an audit of the network.
use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use super::{DomainRole, ProviderId};

const LIMIT: usize = 32;
const TTL_SECONDS: u64 = 24 * 60 * 60;
static OBSERVED: LazyLock<Mutex<Observations>> =
    LazyLock::new(|| Mutex::new(Observations::default()));

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct DomainObservation {
    pub provider: ProviderId,
    pub hostname: String,
    pub role: DomainRole,
    pub observed_at_unix_seconds: u64,
}

#[derive(Default)]
struct Observations(VecDeque<DomainObservation>);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn hostname(value: &str) -> Option<String> {
    let name = value.strip_suffix('.').unwrap_or(value);
    if name.len() > 253
        || !name.is_ascii()
        || name.parse::<std::net::IpAddr>().is_ok()
        || !name.contains('.')
        || !name
            .rsplit('.')
            .next()?
            .bytes()
            .any(|b| b.is_ascii_alphabetic())
        || name.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return None;
    }
    Some(name.to_ascii_lowercase())
}

impl Observations {
    fn prune(&mut self, now: u64) {
        self.0.retain(|entry| {
            now >= entry.observed_at_unix_seconds
                && now - entry.observed_at_unix_seconds < TTL_SECONDS
        });
    }

    fn record(&mut self, provider: ProviderId, role: DomainRole, host: &str, now: u64) {
        let Some(hostname) = hostname(host) else {
            return;
        };
        self.prune(now);
        self.0.retain(|entry| {
            (entry.provider, entry.role, entry.hostname.as_str()) != (provider, role, &hostname)
        });
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back(DomainObservation {
            provider,
            hostname,
            role,
            observed_at_unix_seconds: now,
        });
    }
}

/// Called only after an existing adapter has validated a responding HTTPS host.
pub(crate) fn record(provider: ProviderId, role: DomainRole, host: &str) {
    if let Ok(mut observed) = OBSERVED.lock() {
        observed.record(provider, role, host, now());
    }
}

/// Collect only hosts already permitted by the caller-directed VK adapter.
pub fn observe_vk_response(host: &str, role: DomainRole) {
    let accepted = match role {
        DomainRole::ManualApi => host == super::VK_MANUAL_API_HOST,
        DomainRole::Media => super::vk_media_host(host),
        _ => false,
    };
    if accepted {
        record(ProviderId::VkMusic, role, host);
    }
}

pub fn observe_endpoint_check(provider: crate::MusicProvider, host: &str) {
    let definition = provider.definition();
    if definition.check_host == Some(host) {
        record(definition.id, DomainRole::Connectivity, host);
    }
}

pub fn observed_domains() -> Vec<DomainObservation> {
    OBSERVED.lock().map_or_else(
        |_| Vec::new(),
        |mut observed| {
            observed.prune(now());
            observed.0.iter().rev().cloned().collect()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hostnames_are_kept_and_samples_are_bounded() {
        assert_eq!(hostname("CDN.Example.org."), Some("cdn.example.org".into()));
        for invalid in [
            "https://example.org",
            "user@example.org",
            "example.org?secret=1",
            "example.org/a",
            "example.org:443",
            "127.0.0.1",
            "127.1",
            "::1",
            "a..org",
            "localhost",
            "bad-.org",
        ] {
            assert!(hostname(invalid).is_none(), "{invalid}");
        }
        let mut observations = Observations::default();
        for n in 0..(LIMIT + 2) {
            observations.record(
                ProviderId::HitmosFm,
                DomainRole::Media,
                &format!("{n}.example.org"),
                10,
            );
        }
        assert_eq!(observations.0.len(), LIMIT);
        assert_eq!(observations.0[0].hostname, "2.example.org");
        observations.record(ProviderId::HitmosFm, DomainRole::Media, "2.example.org", 15);
        assert_eq!(observations.0.len(), LIMIT);
        assert_eq!(observations.0.back().unwrap().observed_at_unix_seconds, 15);
        observations.prune(10 + TTL_SECONDS);
        assert_eq!(observations.0.len(), 1);
    }
}
