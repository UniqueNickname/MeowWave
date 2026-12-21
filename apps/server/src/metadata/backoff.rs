//! Independent provider circuits shared across foreground and background requests.
use std::time::Duration;
use tokio::time::Instant;

pub(super) struct RequestGate {
    pub(super) next: Instant,
    provider: &'static str,
    retry_until: Option<Instant>,
    failures: u32,
}

impl RequestGate {
    pub(super) fn new() -> Self {
        Self::for_provider("MusicBrainz")
    }

    pub(super) fn for_provider(provider: &'static str) -> Self {
        Self {
            next: Instant::now(),
            provider,
            retry_until: None,
            failures: 0,
        }
    }

    pub(super) fn blocked(&self) -> bool {
        self.retry_until.is_some_and(|until| until > Instant::now())
    }

    pub(super) fn retry_after(&self) -> Option<u64> {
        let remaining = self.retry_until?.checked_duration_since(Instant::now())?;
        Some(remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0))
    }

    pub(super) fn failure(&mut self, reason: &str, retry_after: Option<u64>) {
        self.failures = self.failures.saturating_add(1);
        let backoff = (30_u64 << self.failures.saturating_sub(1).min(4)).min(300);
        let delay = backoff.max(retry_after.unwrap_or(0));
        self.retry_until = Some(Instant::now() + Duration::from_secs(delay));
        // One warning per outage, not one warning per seed or retry.
        if self.failures == 1 || super::debug_enabled() {
            eprintln!("{}: {reason}; retry in {delay}s", self.provider);
        }
    }

    pub(super) fn success(&mut self) {
        if self.failures != 0 {
            eprintln!("{}: connection restored", self.provider);
        }
        self.failures = 0;
        self.retry_until = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_is_bounded_and_respects_retry_after() {
        let mut gate = RequestGate::new();
        assert!(!gate.blocked());
        for expected in [30, 60, 120, 240, 300, 300] {
            gate.failure("fixture", None);
            assert!(gate.blocked());
            let remaining = gate.retry_until.unwrap() - Instant::now();
            assert!(remaining <= Duration::from_secs(expected));
            assert!(remaining > Duration::from_secs(expected - 1));
        }
        gate.failure("fixture", Some(900));
        assert!(gate.retry_until.unwrap() - Instant::now() > Duration::from_secs(899));
        gate.success();
        assert!(!gate.blocked());
        gate.failure("fixture", None);
        assert!(gate.retry_until.unwrap() - Instant::now() <= Duration::from_secs(30));
    }
}
