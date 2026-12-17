use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn analyze_slot(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    package: &runtime::Package,
    key: &str,
    parallelism: u8,
    slot: usize,
) -> (usize, u8, Result<Option<bool>, ()>) {
    let result = analyze_track(auth, scope, model, package, key, parallelism, slot).await;
    if result.is_err() {
        activity::slot_phase(auth, slot, "retry");
    }
    (slot, parallelism, result)
}

#[allow(clippy::too_many_arguments)]
async fn analyze_track(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    package: &runtime::Package,
    key: &str,
    parallelism: u8,
    slot: usize,
) -> Result<Option<bool>, ()> {
    let started = Instant::now();
    if paused(auth) || !scope.current(auth).await {
        return Err(());
    }
    let Some(file) = next_file(auth, scope, key, slot).await? else {
        return Ok(None);
    };
    if paused(auth) || !scope.current(auth).await {
        activity::slot_phase(auth, slot, "paused");
        return Ok(Some(false));
    }
    let Some(claim) = acquire_claim(auth, scope, model, key, &file, slot).await? else {
        return Ok(Some(false));
    };
    let (complete, elapsed_ms) = match claim {
        Claim::Cached => (true, None),
        Claim::Busy { .. } => unreachable!("acquire_claim handles busy responses"),
        Claim::Leased { id, fence } => {
            // A canonical alias may resolve to an already owned lease. Never
            // launch another process for the same active server job.
            if !auth
                .work
                .analysis_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim(id)
            {
                defer(auth, scope, key, &file, 30).await?;
                activity::slot_phase(auth, slot, "busy");
                return Ok(Some(false));
            }
            let complete = process(auth, scope, &file, package, id, fence, model.dim, slot).await;
            auth.work
                .analysis_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .release_claim(id);
            if !complete {
                activity::slot_phase(auth, slot, "retry");
            }
            let elapsed = complete.then(|| started.elapsed().as_millis().max(1) as i64);
            (complete, elapsed)
        }
    };
    if complete {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
            .await
            .map_err(|_| ())?;
        if profile.device != scope.device {
            return Err(());
        }
        timing::complete(
            &mut profile.database,
            scope,
            &file,
            key,
            elapsed_ms,
            parallelism,
        )
        .await
        .map_err(|_| ())?;
        if elapsed_ms.is_some() {
            let flow = auth
                .work
                .analysis_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .flow_elapsed(scope, parallelism);
            if let Some(ms) = flow {
                let _ = timing::record_flow(
                    &mut profile.database,
                    &scope.device.to_string(),
                    key,
                    parallelism,
                    ms,
                )
                .await;
            }
        }
        activity::slot_phase(auth, slot, "complete");
    }
    Ok(Some(complete && elapsed_ms.is_some()))
}

// Capacity and request throttling are not failed audio analyses. Keep the
// same reserved file instead of marking successive tracks for a five-minute retry.
async fn acquire_claim(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    key: &str,
    file: &VerifiedFile,
    slot: usize,
) -> Result<Option<Claim>, ()> {
    let started = Instant::now();
    loop {
        if paused(auth) || !scope.current(auth).await {
            return Ok(None);
        }
        activity::slot_phase(auth, slot, "claiming");
        let claim: Result<Claim, AuthError> = scope.request(auth, &format!("{BASE}/claims"), Some(json!({
            "recording_id": file.recording, "model_id": model.id, "model_version": model.version,
            "artifact_digest": model.artifact_digest, "file_digest": file.digest,
        }))).await;
        let (phase, delay) = match claim {
            Ok(Claim::Busy { reason }) if reason.as_deref() == Some("capacity") => {
                ("waiting_capacity", 15)
            }
            Ok(Claim::Busy { reason }) => {
                let delay = if reason.as_deref() == Some("retry") {
                    300
                } else {
                    30
                };
                defer(auth, scope, key, file, delay).await?;
                activity::slot_phase(auth, slot, "busy");
                return Ok(None);
            }
            Ok(claim) => return Ok(Some(claim)),
            Err(AuthError::RateLimitExceeded) => ("rate_limited", 60),
            Err(error) => {
                eprintln!(
                    "Embedding analysis {}: claim failed: {error:?}",
                    file.recording
                );
                defer(auth, scope, key, file, 30).await?;
                return Err(());
            }
        };
        activity::slot_phase(auth, slot, phase);
        if started.elapsed() >= Duration::from_secs(90) {
            defer(auth, scope, key, file, delay).await?;
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_secs(delay as u64)).await;
    }
}

async fn defer(
    auth: &AuthClient,
    scope: &Scope,
    key: &str,
    file: &VerifiedFile,
    seconds: i64,
) -> Result<(), ()> {
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path))
        .await
        .map_err(|_| ())?;
    if profile.device != scope.device {
        return Err(());
    }
    sqlx::query(
        "UPDATE local_embedding_analysis SET retry_after=unixepoch()+?1
         WHERE device_id=?2 AND recording_id=?3 AND asset_id=?4 AND model_key=?5 AND complete=0",
    )
    .bind(seconds)
    .bind(scope.device.to_string())
    .bind(file.recording.to_string())
    .bind(&file.asset_id)
    .bind(key)
    .execute(&mut profile.database)
    .await
    .map_err(|_| ())?;
    Ok(())
}
