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
    activity::slot_phase(auth, slot, "claiming");
    let claim: Result<Claim, AuthError> = scope.request(auth, &format!("{BASE}/claims"), Some(json!({
        "recording_id": file.recording, "model_id": model.id, "model_version": model.version,
        "artifact_digest": model.artifact_digest, "file_digest": file.digest,
    }))).await;
    let claim = match claim {
        Ok(claim) => claim,
        Err(AuthError::RateLimitExceeded) => {
            activity::slot_phase(auth, slot, "retry");
            drop(file);
            tokio::time::sleep(SCAN).await;
            return Ok(Some(false));
        }
        Err(_) => return Err(()),
    };
    let (complete, elapsed_ms) = match claim {
        Claim::Cached => (true, None),
        Claim::Busy => {
            activity::slot_phase(auth, slot, "busy");
            // Do not drain the queue into retry when the server is full.
            drop(file);
            tokio::time::sleep(SCAN).await;
            return Ok(Some(false));
        }
        Claim::Leased { id, fence } => {
            // A canonical alias may resolve to an already owned lease. Never
            // launch another process for the same active server job.
            if !auth
                .analysis_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim(id)
            {
                activity::slot_phase(auth, slot, "busy");
                return Ok(Some(false));
            }
            activity::slot_phase(auth, slot, "analyzing");
            let complete = process(auth, scope, &file, package, id, fence, model.dim, slot).await;
            auth.analysis_activity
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
