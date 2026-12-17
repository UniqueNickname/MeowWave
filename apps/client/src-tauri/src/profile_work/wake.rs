//! Process-local notices. Durable work and identifiers remain in each domain.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::watch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lane {
    Reports,
    Downloads,
    AudioOffer,
    LyricsOffer,
    Analysis,
    Maintenance,
}

impl Lane {
    pub(crate) const ALL: [Self; 6] = [
        Self::Reports,
        Self::Downloads,
        Self::AudioOffer,
        Self::LyricsOffer,
        Self::Analysis,
        Self::Maintenance,
    ];
}

#[derive(Default)]
pub(crate) struct Wake {
    lanes: [watch::Sender<u64>; 6],
    profile: watch::Sender<u64>,
    switching: AtomicUsize,
    cleanup_suspended: AtomicUsize,
    cleanup_barrier: std::sync::Mutex<()>,
    offline: AtomicBool,
}

impl Wake {
    pub(crate) fn notice(&self, lane: Lane) {
        self.lanes[lane as usize].send_modify(|value| *value = value.wrapping_add(1));
    }

    pub(crate) fn listen(&self, lane: Lane) -> watch::Receiver<u64> {
        self.lanes[lane as usize].subscribe()
    }

    pub(crate) fn profile(&self) -> watch::Receiver<u64> {
        self.profile.subscribe()
    }

    pub(crate) fn profile_changed(&self) {
        self.profile
            .send_modify(|value| *value = value.wrapping_add(1));
    }

    pub(crate) fn switching(&self) -> bool {
        self.switching.load(Ordering::Acquire) != 0
    }

    pub(crate) fn switching_profile(&self) -> Suspension<'_> {
        self.switching.fetch_add(1, Ordering::AcqRel);
        self.profile_changed();
        Suspension {
            counter: &self.switching,
            wake: self,
            profile: true,
        }
    }

    pub(crate) fn suspend_cleanup(&self) -> Suspension<'_> {
        let _barrier = self
            .cleanup_barrier
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.cleanup_suspended.fetch_add(1, Ordering::AcqRel);
        Suspension {
            counter: &self.cleanup_suspended,
            wake: self,
            profile: false,
        }
    }

    pub(crate) fn cleanup_allowed(&self) -> bool {
        self.cleanup_suspended.load(Ordering::Acquire) == 0
    }

    pub(crate) fn allow_retirement<T>(&self, retire: impl FnOnce() -> T) -> Option<T> {
        let _barrier = self
            .cleanup_barrier
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.cleanup_allowed().then(retire)
    }

    pub(crate) fn offline(&self) -> bool {
        self.offline.load(Ordering::Relaxed)
    }

    pub(crate) fn connection(&self, offline: bool) {
        if self.offline.swap(offline, Ordering::Relaxed) && !offline {
            for lane in Lane::ALL {
                self.notice(lane);
            }
        }
    }
}

pub(crate) struct Suspension<'a> {
    counter: &'a AtomicUsize,
    wake: &'a Wake,
    profile: bool,
}

impl Drop for Suspension<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
        if self.profile {
            self.wake.profile_changed();
        } else {
            self.wake.notice(Lane::Maintenance);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logout_epoch_stops_old_work_even_if_same_account_reconnects() {
        let wake = Wake::default();
        let mut profile = wake.profile();
        let initial = *profile.borrow_and_update();
        {
            let _switching = wake.switching_profile();
            assert!(wake.switching());
            assert!(profile.has_changed().unwrap());
        }
        assert!(!wake.switching());
        assert_ne!(*profile.borrow_and_update(), initial);
    }

    #[test]
    fn connection_recovery_wakes_lanes_once_and_intents_do_not_wake_other_queues() {
        let wake = Wake::default();
        let mut downloads = wake.listen(Lane::Downloads);
        let mut lyrics = wake.listen(Lane::LyricsOffer);
        wake.notice(Lane::Downloads);
        assert!(downloads.has_changed().unwrap());
        assert!(!lyrics.has_changed().unwrap());
        downloads.borrow_and_update();

        wake.connection(true);
        assert!(wake.offline());
        assert!(!downloads.has_changed().unwrap());
        wake.connection(false);
        assert!(downloads.has_changed().unwrap());
        assert!(lyrics.has_changed().unwrap());
        lyrics.borrow_and_update();
        wake.connection(false);
        assert!(!lyrics.has_changed().unwrap());
    }

    #[test]
    fn disabling_cleanup_before_settings_lock_blocks_retirement() {
        let wake = Wake::default();
        let mut maintenance = wake.listen(Lane::Maintenance);
        let stopped = wake.suspend_cleanup();
        assert!(wake
            .allow_retirement(|| panic!("retired while disabling"))
            .is_none());
        let second = wake.suspend_cleanup();
        drop(stopped);
        assert!(!wake.cleanup_allowed());
        drop(second);
        assert_eq!(wake.allow_retirement(|| 7), Some(7));
        assert!(maintenance.has_changed().unwrap());
        maintenance.borrow_and_update();
    }
}
