use std::time::Duration;

use tauri::{AppHandle, Manager};
use tokio::sync::watch;

use super::schedule::{defer_expensive, Outcome, Schedule};
use crate::{
    audio::AudioService,
    auth::{AuthClient, AuthError},
    downloads::{self, DownloadService},
    library::{
        catalog, local_audio::analysis, local_profile::profile_scope, lyrics_storage,
        storage_fallback,
    },
    profile_work::wake::Lane,
};

#[derive(Default)]
struct Local {
    audio: storage_fallback::Cursor,
    lyrics: lyrics_storage::upload::Cursor,
    model: analysis::ModelProbe,
    availability: crate::library::local_audio::managed::reconcile::Cursor,
    availability_synced: Option<std::time::Instant>,
    waiting_downloads: crate::library::local_audio::auto_download::waiting::Cursor,
}

pub(super) async fn run(app: AppHandle, lane: Lane, mut stop: watch::Receiver<bool>) {
    let auth = app.state::<AuthClient>();
    let audio = app.state::<AudioService>();
    let downloads = app.state::<DownloadService>();
    let mut wake = auth.wake.listen(lane);
    let mut profile = auth.wake.profile();
    let mut playback = audio.playback_activity();
    let mut local = Local::default();
    let mut schedule = Schedule::default();

    loop {
        if *stop.borrow() {
            return;
        }
        if profile.has_changed().unwrap_or(true) {
            profile.borrow_and_update();
            local = Local::default();
            schedule = Schedule::default();
            if lane == Lane::Analysis {
                auth.work
                    .analysis_activity
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .current = None;
            }
        }
        // Consume prior notifications before the pass, not afterwards: work
        // queued during a pass must still wake the next pass.
        wake.borrow_and_update();
        playback.borrow_and_update();
        let outcome = {
            let pass = step(lane, &auth, &audio, &downloads, &mut local);
            tokio::pin!(pass);
            let completed = tokio::select! {
                biased;
                _ = stop.changed() => {
                    if lane == Lane::Downloads && downloads.committing() {
                        pass.await;
                    }
                    return;
                },
                _ = profile.changed() => {
                    // Once a download enters its file/SQLite commit, finish
                    // that old-profile commit before releasing the write gate.
                    if lane == Lane::Downloads && downloads.committing() {
                        pass.await;
                    }
                    None
                },
                result = &mut pass => Some(result),
            };
            completed
        };
        let Some(outcome) = outcome else {
            local = Local::default();
            schedule = Schedule::default();
            if lane == Lane::Analysis {
                auth.work
                    .analysis_activity
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .current = None;
            }
            continue;
        };
        let idle = idle_period(lane);
        let delay = schedule.delay(outcome, idle);
        let wakeable = !matches!(outcome, Outcome::Retry(_));
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = wait_unseen(&mut profile) => {},
            _ = coalesced_wake(&mut wake), if wakeable => {},
            _ = playback.changed(), if wakeable && matches!(lane, Lane::AudioOffer | Lane::Analysis | Lane::Maintenance | Lane::Downloads) => {},
            _ = tokio::time::sleep(delay) => {},
        }
    }
}

async fn coalesced_wake(receiver: &mut watch::Receiver<u64>) {
    let _ = receiver.changed().await;
    tokio::time::sleep(Duration::from_millis(250)).await;
}

async fn wait_unseen(receiver: &mut watch::Receiver<u64>) {
    // Do not consume the epoch in the delay phase; the next pass must reset
    // cursors even when a logout and login happened between two polls.
    let mut listener = receiver.clone();
    let _ = listener.changed().await;
}

fn idle_period(lane: Lane) -> Duration {
    Duration::from_secs(match lane {
        Lane::Reports | Lane::Downloads => 20,
        Lane::AudioOffer | Lane::LyricsOffer | Lane::Analysis => 60,
        Lane::Maintenance => 900,
    })
}

fn battery_saver() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    (unsafe { GetSystemPowerStatus(&mut status) }) != 0
        && (status.ACLineStatus == 0 || status.SystemStatusFlag != 0)
}

async fn step(
    lane: Lane,
    auth: &AuthClient,
    audio: &AudioService,
    downloads: &DownloadService,
    local: &mut Local,
) -> Outcome {
    if auth.wake.switching() || profile_scope(auth).await.is_err() {
        return Outcome::Idle;
    }
    let foreground = audio.playback_busy();
    let expensive = matches!(lane, Lane::Analysis | Lane::AudioOffer | Lane::Maintenance);
    if defer_expensive(expensive, foreground, expensive && battery_saver()) {
        return Outcome::Deferred;
    }
    if auth.network_reauth_required() && lane != Lane::Downloads {
        return Outcome::Idle;
    }

    match lane {
        Lane::Reports => {
            let first = catalog::verified_sources::flush(auth).await;
            if auth.wake.offline() && first.is_err() {
                local.availability_synced = None;
                return auth_outcome(lane, first);
            }
            let second = catalog::observations::flush_one(auth).await;
            // Keep admission and policy revocation moving on reconnect even if
            // a source lookup failed; these are independent durable reports.
            let storage = crate::library::storage_audio_sync::flush(auth).await;
            let refresh = local
                .availability_synced
                .is_none_or(|last| last.elapsed() >= Duration::from_secs(900));
            let availability =
                crate::library::sync_snapshot::flush_availability(auth, refresh).await;
            if (refresh && availability.is_ok()) || matches!(&availability, Ok(true)) {
                local.availability_synced = Some(std::time::Instant::now());
            }
            match (first, second, storage, availability) {
                (Ok(a), Ok(b), Ok(c), Ok(d)) => work(a || b || c || d),
                (Err(e), _, _, _) | (_, Err(e), _, _) | (_, _, Err(e), _) | (_, _, _, Err(e)) => {
                    auth_outcome(lane, Err(e))
                }
            }
        }
        Lane::Downloads => {
            // Repair only verified local files, even when offline. Report and
            // queue reconciliation are bounded so neither blocks new work.
            if let Some(_lease) = downloads.maintenance_guard() {
                match crate::library::local_audio::managed::reconcile::step(
                    auth,
                    &mut local.availability,
                )
                .await
                {
                    Ok(_) if local.availability.has_more() => return Outcome::Progress,
                    Ok(_) => {}
                    Err(error) => log(lane, &downloads::error_code(&error)),
                }
            }
            if !auth.wake.offline() && !auth.network_reauth_required() {
                match crate::library::local_audio::auto_download::waiting::step(
                    auth,
                    &mut local.waiting_downloads,
                )
                .await
                {
                    Ok(_) if local.waiting_downloads.has_more() => return Outcome::Progress,
                    Ok(_) => {}
                    Err(error) => log(lane, &downloads::error_code(&error)),
                }
            }
            // Existing imports and explicit queued requests still run. Do
            // not start speculative like/playlist downloads during playback.
            match downloads
                .reconcile_likes(
                    auth,
                    !foreground && !auth.wake.offline() && !auth.network_reauth_required(),
                )
                .await
            {
                Ok(progress) => work(progress),
                // The durable intent remains pending; yield the local slot so
                // another ready recording can be copied without error backoff.
                Err(
                    crate::audio::AudioError::DownloadStorageWaiting
                    | crate::audio::AudioError::DownloadWaitingForSource,
                ) => Outcome::Progress,
                Err(crate::audio::AudioError::DownloadBusy) => Outcome::Deferred,
                Err(error) => {
                    log(lane, &downloads::error_code(&error));
                    Outcome::Retry(Duration::ZERO)
                }
            }
        }
        Lane::AudioOffer => offer(auth, storage_fallback::step(auth, &mut local.audio).await),
        Lane::LyricsOffer => offer(
            auth,
            lyrics_storage::upload::step(auth, &mut local.lyrics).await,
        ),
        Lane::Analysis => {
            if analysis::analyze_next(auth, &mut local.model)
                .await
                .is_err()
            {
                log(lane, "ANALYSIS_STEP_FAILED");
                Outcome::Retry(Duration::ZERO)
            } else {
                offer(auth, None)
            }
        }
        Lane::Maintenance => {
            if auth.wake.offline() || !auth.wake.cleanup_allowed() {
                return Outcome::Deferred;
            }
            let Some(_lease) = downloads.maintenance_guard() else {
                return Outcome::Deferred;
            };
            if let Err(error) = audio.maintain(auth).await {
                log(lane, &downloads::error_code(&error));
            }
            Outcome::Idle
        }
    }
}

fn offer(auth: &AuthClient, progress: Option<()>) -> Outcome {
    if auth.wake.offline() {
        Outcome::Retry(Duration::from_secs(30))
    } else {
        work(progress.is_some())
    }
}

fn work(progress: bool) -> Outcome {
    if progress {
        Outcome::Progress
    } else {
        Outcome::Idle
    }
}

fn auth_outcome(lane: Lane, result: Result<bool, AuthError>) -> Outcome {
    match result {
        Ok(progress) => work(progress),
        Err(AuthError::AuthSessionExpired | AuthError::AuthReauthRequired) => Outcome::Idle,
        Err(error) => {
            let delay = match error {
                AuthError::RetryAfter {
                    retry_after_seconds,
                    ..
                } => Duration::from_secs(retry_after_seconds.into()),
                AuthError::ServerUnreachable => Duration::from_secs(30),
                _ => Duration::ZERO,
            };
            log(lane, &downloads::error_code(&error));
            Outcome::Retry(delay)
        }
    }
}

fn log(lane: Lane, code: &str) {
    eprintln!("meowwave background worker={lane:?} code={code}");
}
