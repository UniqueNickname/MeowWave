//! Rolling pool: refill freed slots independently, with a live local limit.
use std::{
    future::{poll_fn, Future},
    pin::Pin,
    task::Poll,
};

use super::*;

async fn next<F: Future>(jobs: &mut [Option<Pin<Box<F>>>]) -> F::Output {
    poll_fn(|cx| {
        for job in jobs.iter_mut() {
            if let Some(Poll::Ready(value)) = job.as_mut().map(|future| future.as_mut().poll(cx)) {
                *job = None;
                return Poll::Ready(value);
            }
        }
        Poll::Pending
    })
    .await
}

pub(super) async fn run(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    package: &runtime::Package,
    key: &str,
    mut limit: u8,
) -> Result<(), ()> {
    let mut jobs: Vec<_> = (0..settings::MAX_PARALLELISM).map(|_| None).collect();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut sample_started = Instant::now();
    let mut exhausted = false;
    let mut completed = false;
    let mut failed = false;
    let mut stopping = false;

    loop {
        if !stopping && !exhausted {
            let mut active = jobs.iter().filter(|job| job.is_some()).count();
            for (slot, job) in jobs.iter_mut().enumerate() {
                if active >= usize::from(limit) {
                    break;
                }
                if job.is_none() {
                    auth.analysis_activity
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clear_slot(slot);
                    *job = Some(Box::pin(slots::analyze_slot(
                        auth, scope, model, package, key, limit, slot,
                    )));
                    active += 1;
                }
            }
        }
        if jobs.iter().all(Option::is_none) {
            break;
        }
        tokio::select! {
            result = next(&mut jobs) => {
                let (_, launched_limit, result) = result;
                match result {
                    Ok(Some(true)) => {
                        completed = true;
                        if launched_limit == limit && !stopping {
                            let elapsed = sample_started.elapsed().as_millis().max(1) as i64;
                            sample_started = Instant::now();
                            if let Ok(mut profile) = LocalAudioProfile::open(auth, Some(&scope.path)).await {
                                if profile.device == scope.device {
                                    let _ = timing::record_flow(
                                        &mut profile.database, &scope.device.to_string(), key, limit, elapsed,
                                    ).await;
                                }
                            }
                        }
                    }
                    Ok(Some(false)) => {}
                    Ok(None) => exhausted = true,
                    Err(()) => {
                        failed = true;
                        exhausted = true;
                    }
                }
            }
            _ = tick.tick() => {
                if paused(auth) || !scope.current(auth).await {
                    stopping = true;
                    continue;
                }
                if let Ok(mut profile) = LocalAudioProfile::open(auth, Some(&scope.path)).await {
                    if profile.device == scope.device {
                        if let Ok(next) = settings::read(&mut profile.database, scope.device).await {
                            if next != limit {
                                limit = next;
                                sample_started = Instant::now();
                                auth.analysis_activity
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .parallelism(limit);
                            }
                        }
                    }
                }
                exhausted = false;
            }
        }
    }
    let phase = if stopping {
        "paused"
    } else if completed {
        "complete"
    } else if failed {
        "retry"
    } else {
        "idle"
    };
    activity::phase(auth, phase);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_fast_slot_can_be_refilled_while_the_slow_slot_is_still_running() {
        async fn work(delay: Duration, id: u8) -> u8 {
            tokio::time::sleep(delay).await;
            id
        }
        let mut jobs = [
            Some(Box::pin(work(Duration::from_secs(30), 1))),
            Some(Box::pin(work(Duration::from_millis(5), 2))),
        ];
        let first = tokio::time::timeout(Duration::from_secs(1), next(&mut jobs))
            .await
            .unwrap();
        assert_eq!(first, 2);
        assert!(jobs[0].is_some());
        assert!(jobs[1].is_none());
        jobs[1] = Some(Box::pin(work(Duration::from_millis(5), 3)));
        let replacement = tokio::time::timeout(Duration::from_secs(1), next(&mut jobs))
            .await
            .unwrap();
        assert_eq!(replacement, 3);
        assert!(jobs[0].is_some());
    }
}
