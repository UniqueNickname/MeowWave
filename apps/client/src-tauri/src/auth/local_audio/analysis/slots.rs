use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) async fn analyze_slot(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    package: &runtime::Package,
    key: &str,
    started: Instant,
    parallelism: u8,
    slot: usize,
) -> Result<bool, ()> {
    if slot >= usize::from(parallelism) {
        return Ok(false);
    }
    let result = analyze_track(auth, scope, model, package, key, started, parallelism, slot).await;
    if result.is_err() {
        activity::slot_phase(auth, slot, "retry");
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn analyze_track(
    auth: &AuthClient,
    scope: &Scope,
    model: &Model,
    package: &runtime::Package,
    key: &str,
    started: Instant,
    parallelism: u8,
    slot: usize,
) -> Result<bool, ()> {
    let Some(file) = next_file(auth, scope, key, slot).await? else {
        return Ok(false);
    };
    if paused(auth) || !scope.current(auth).await {
        activity::slot_phase(auth, slot, "paused");
        return Ok(false);
    }
    activity::slot_phase(auth, slot, "claiming");
    let claim: Claim = scope.request(auth, &format!("{BASE}/claims"), Some(json!({
        "recording_id": file.recording, "model_id": model.id, "model_version": model.version,
        "artifact_digest": model.artifact_digest, "file_digest": file.digest,
    }))).await.map_err(|_| ())?;
    let (complete, elapsed_ms) = match claim {
        Claim::Cached => (true, None),
        Claim::Busy => {
            activity::slot_phase(auth, slot, "busy");
            (false, None)
        }
        Claim::Leased { id, fence } => {
            // A canonical alias may resolve to an already owned lease. Never
            // launch another process for the same server job in this batch.
            if !auth
                .analysis_activity
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .claim(id)
            {
                activity::slot_phase(auth, slot, "busy");
                return Ok(false);
            }
            activity::slot_phase(auth, slot, "analyzing");
            let complete = process(auth, scope, &file, package, id, fence, model.dim, slot).await;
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
        activity::slot_phase(auth, slot, "complete");
    }
    Ok(complete && elapsed_ms.is_some())
}

