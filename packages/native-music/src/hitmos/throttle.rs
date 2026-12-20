//! All Hitmo mirrors and media requests share the same provider cooldown.
use crate::{retry_after, MusicError};
use reqwest::{header::HeaderMap, StatusCode};
use std::{
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

#[derive(Default)]
struct Gate {
    last: Option<Instant>,
    cooldown: Option<Instant>,
}

impl Gate {
    fn enter(&mut self, now: Instant) -> Result<Duration, MusicError> {
        if self.cooldown.is_some_and(|end| now < end) {
            return Err(MusicError::DiscoveryBusy);
        }
        let delay = self.last.map_or(Duration::ZERO, |last| {
            Duration::from_secs(1).saturating_sub(now.saturating_duration_since(last))
        });
        if delay.is_zero() {
            self.last = Some(now);
        }
        Ok(delay)
    }

    fn response(
        &mut self,
        status: StatusCode,
        headers: &HeaderMap,
        now: Instant,
        wall_clock: SystemTime,
    ) -> Result<(), MusicError> {
        if status != StatusCode::TOO_MANY_REQUESTS {
            return Ok(());
        }
        let until = retry_after::deadline(now, retry_after::delay(headers, wall_clock));
        self.cooldown = Some(self.cooldown.map_or(until, |old| old.max(until)));
        Err(MusicError::DiscoveryBusy)
    }
}

static GATE: Mutex<Gate> = Mutex::new(Gate {
    last: None,
    cooldown: None,
});

pub(super) async fn wait() -> Result<(), MusicError> {
    loop {
        let delay = GATE
            .lock()
            .map_err(|_| MusicError::ProviderFailed)?
            .enter(Instant::now())?;
        if delay.is_zero() {
            return Ok(());
        }
        tokio::time::sleep(delay).await;
    }
}

pub(super) fn check(status: StatusCode, headers: &HeaderMap) -> Result<(), MusicError> {
    GATE.lock()
        .map_err(|_| MusicError::ProviderFailed)?
        .response(status, headers, Instant::now(), SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderValue, RETRY_AFTER};

    #[test]
    fn rate_limit_stops_all_hitmo_requests_until_the_advertised_time() {
        let mut gate = Gate::default();
        let now = Instant::now();
        assert_eq!(gate.enter(now), Ok(Duration::ZERO));
        let mut headers = HeaderMap::new();
        headers.insert(RETRY_AFTER, HeaderValue::from_static("45"));
        assert_eq!(
            gate.response(
                StatusCode::TOO_MANY_REQUESTS,
                &headers,
                now,
                SystemTime::UNIX_EPOCH,
            ),
            Err(MusicError::DiscoveryBusy),
        );
        assert_eq!(
            gate.enter(now + Duration::from_secs(44)),
            Err(MusicError::DiscoveryBusy)
        );
        assert_eq!(
            gate.enter(now + Duration::from_secs(45)),
            Ok(Duration::ZERO)
        );
    }
}
