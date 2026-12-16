use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Idle,
    Progress,
    Deferred,
    Retry(Duration),
}

#[derive(Default)]
pub(super) struct Schedule {
    failures: u32,
}

impl Schedule {
    pub(super) fn delay(&mut self, outcome: Outcome, idle: Duration) -> Duration {
        match outcome {
            Outcome::Retry(minimum) => {
                let base = Duration::from_secs((5_u64 << self.failures.min(5)).min(120));
                self.failures = self.failures.saturating_add(1);
                base.max(minimum)
            }
            result => {
                self.failures = 0;
                match result {
                    Outcome::Idle => idle,
                    Outcome::Progress => Duration::from_secs(2),
                    Outcome::Deferred => Duration::from_secs(20),
                    Outcome::Retry(_) => unreachable!(),
                }
            }
        }
    }
}

pub(super) fn defer_expensive(expensive: bool, playback: bool, battery: bool) -> bool {
    expensive && (playback || battery)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_and_battery_only_defer_expensive_background_lanes() {
        assert!(!defer_expensive(true, false, false));
        assert!(defer_expensive(true, true, false));
        assert!(defer_expensive(true, false, true));
        assert!(!defer_expensive(false, true, true));
    }

    #[test]
    fn backoff_caps_and_resets_only_after_success_or_a_new_context() {
        let mut s = Schedule::default();
        let idle = Duration::from_secs(60);
        assert_eq!(s.delay(Outcome::Retry(Duration::ZERO), idle).as_secs(), 5);
        assert_eq!(s.delay(Outcome::Retry(Duration::ZERO), idle).as_secs(), 10);
        assert_eq!(
            s.delay(Outcome::Retry(Duration::from_secs(500)), idle)
                .as_secs(),
            500
        );
        for _ in 0..20 {
            s.delay(Outcome::Retry(Duration::ZERO), idle);
        }
        assert_eq!(s.delay(Outcome::Retry(Duration::ZERO), idle).as_secs(), 120);
        assert_eq!(s.delay(Outcome::Progress, idle).as_secs(), 2);
        assert_eq!(s.delay(Outcome::Retry(Duration::ZERO), idle).as_secs(), 5);
        assert_eq!(s.delay(Outcome::Idle, idle), idle);
    }
}
