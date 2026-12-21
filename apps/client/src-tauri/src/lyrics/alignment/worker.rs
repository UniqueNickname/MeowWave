use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use tauri::{AppHandle, Manager};
use uuid::Uuid;

use super::{
    input,
    queue::{self, Claim, Failure},
    runner, view,
};
use crate::{
    auth::AuthClient,
    library::local_profile::{self, LocalProfile, LocalScope, ProfileScope},
    lyrics::service::LyricsService,
};

pub(crate) fn start(app: AppHandle) {
    // One worker per single-instance desktop runtime and exactly one child at a time.
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Some(engine) = runner::engine() {
                let auth = app.state::<AuthClient>();
                let service = app.state::<LyricsService>();
                let _ = tick(&auth, &service, engine).await;
            }
        }
    });
}

async fn tick(auth: &AuthClient, service: &LyricsService, engine: runner::Engine) -> Option<()> {
    let mut profile = LocalProfile::open(auth, None).await.ok()?;
    let scope = profile.scope.clone();
    let lease = ProfileScope {
        path: profile.path.clone(),
        device: profile.scope.device,
    };
    let claim = queue::claim(&mut profile.database, Uuid::new_v4())
        .await
        .ok()??;
    let input = input::load(
        &mut profile,
        service,
        claim.input.recording_id,
        &claim.input.query,
    )
    .await;
    drop(profile);
    let input = match input {
        Ok(input) if input.job.source_hash != claim.input.source_hash => {
            Err(Failure::SourceChanged)
        }
        Ok(input) if input.job.audio_hash != claim.input.audio_hash => Err(Failure::AudioChanged),
        result => result,
    };
    let input = match input {
        Ok(input) => input,
        Err(failure) => return finish(auth, &scope, &claim, Err(failure)).await,
    };
    let allowed = Arc::new(AtomicBool::new(true));
    let token = Arc::clone(&allowed);
    let path = input.path.clone();
    let hash = input.job.audio_hash.clone();
    let lines = input
        .text
        .lines
        .iter()
        .map(|line| line.text.clone())
        .collect();
    let mut computation = tauri::async_runtime::spawn_blocking(move || {
        runner::align(&engine, &path, &hash, lines, || {
            token.load(Ordering::Relaxed)
        })
    });
    let result = loop {
        tokio::select! {
            result = &mut computation => break result.unwrap_or(Err(Failure::AlignmentFailed)),
            () = tokio::time::sleep(Duration::from_millis(350)) => {
                if !still_active(auth, &lease, &scope, &claim).await {
                    allowed.store(false, Ordering::Relaxed);
                    let _ = computation.await; // Kill and reap before claiming again.
                    return None;
                }
            }
        }
    };
    let mut profile = LocalProfile::open(auth, Some(&scope)).await.ok()?;
    // Revalidate source/managed asset identity after decoding. The worker never
    // publishes an answer for an updated song or text, even on a cache race.
    let latest = input::load(
        &mut profile,
        service,
        claim.input.recording_id,
        &claim.input.query,
    )
    .await;
    let result = match (&result, latest) {
        (Ok(_), Ok(current)) if current.job.source_hash != claim.input.source_hash => {
            Err(Failure::SourceChanged)
        }
        (Ok(_), Ok(current)) if current.job.audio_hash != claim.input.audio_hash => {
            Err(Failure::AudioChanged)
        }
        (Ok(result), Ok(current)) if view::candidate(&current, result).is_none() => {
            Err(Failure::AlignmentFailed)
        }
        (Ok(_), Err(failure)) => Err(failure),
        _ => result.as_ref().map_err(|failure| *failure),
    };
    queue::finish(&mut profile.database, &claim, result)
        .await
        .ok()?;
    Some(())
}

async fn still_active(
    auth: &AuthClient,
    lease: &ProfileScope,
    scope: &LocalScope,
    claim: &Claim,
) -> bool {
    if !local_profile::profile_scope(auth)
        .await
        .is_ok_and(|active| &active == lease)
    {
        return false;
    }
    let Ok(mut profile) = LocalProfile::open(auth, Some(scope)).await else {
        return false;
    };
    queue::active(&mut profile.database, claim)
        .await
        .unwrap_or(false)
}

async fn finish(
    auth: &AuthClient,
    scope: &LocalScope,
    claim: &Claim,
    result: Result<&queue::Aligned, Failure>,
) -> Option<()> {
    let mut profile = LocalProfile::open(auth, Some(scope)).await.ok()?;
    queue::finish(&mut profile.database, claim, result)
        .await
        .ok()?;
    Some(())
}
