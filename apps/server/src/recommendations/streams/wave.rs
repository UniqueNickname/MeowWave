use std::time::Duration;
use tokio::sync::Semaphore;

use super::wave_context::{Context, MAX_ISSUED};

use sqlx::SqliteConnection;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, WAVE_COOLDOWN_DAYS, WAVE_COOLDOWN_RELAX_DAYS,
    WAVE_FAMILIAR_PCT,
};
use crate::recommendations::pipeline::{self, diversify_after, Limits};
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::Candidate;

static BATCHES: Semaphore = Semaphore::const_new(4);

pub(super) async fn wave_batch(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    wanted: usize,
    stream: &str,
    issued: &[String],
    now: i64,
) -> Result<Vec<Candidate>, AuthFailure> {
    let wanted = wanted.min(MAX_ISSUED.saturating_sub(issued.len()));
    if wanted == 0 {
        return Ok(Vec::new());
    }
    let _slot = BATCHES
        .try_acquire()
        .map_err(|_| AuthFailure::Unavailable)?;
    tokio::time::timeout(Duration::from_secs(8), async {
        let context = Context::load(db, account, stream, issued, now).await?;
        compute(db, account, wanted, context, now).await
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?
}

async fn compute(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    wanted: usize,
    context: Context,
    now: i64,
) -> Result<Vec<Candidate>, AuthFailure> {
    let user = &account.user_id;
    let pool = pipeline::build_pool(db, user, Some(&account.device_id), now, &context.seen).await?;
    let cooldown = pipeline::recent_issuances(db, user, "wave", WAVE_COOLDOWN_DAYS, now).await?;
    let relaxed =
        pipeline::recent_issuances(db, user, "wave", WAVE_COOLDOWN_RELAX_DAYS, now).await?;
    let direction = context.direction(db, account, now).await?;
    let calibration = pipeline::Calibration::measure(&pool.candidates, None);
    let has_taste = pool.has_taste(&calibration);
    let eligible: Vec<_> = pool
        .candidates
        .iter()
        .filter(|c| {
            !context.seen.contains(&c.id)
                && !context.works.contains(&c.work_id)
                && pool.acoustic_penalty(c) < 1.0
                && if has_taste {
                    pool.daily_relevance(c, &calibration, false)
                } else {
                    c.has_observed_audio()
                }
        })
        .filter(|c| direction.relevance(c))
        .cloned()
        .collect();
    let eligible = pipeline::soft_candidates(&eligible, &cooldown, &relaxed, wanted);
    let mut scores = score_map(
        &pool,
        &eligible,
        user,
        "wave",
        now,
        pipeline::PersonalPolicy::Wave,
    );
    for item in &eligible {
        let density = if direction.artist_open(item) {
            0.0
        } else {
            0.12
        };
        *scores.entry(item.id.clone()).or_default() += direction.adjustment(item) - density;
    }
    let (known, fresh): (Vec<_>, Vec<_>) = eligible.into_iter().partition(|c| c.familiar);
    let limits = Limits {
        artist: PER_ARTIST,
        release: PER_RELEASE,
        work: PER_WORK,
    };
    let mut picked_known = diversify_after(
        known.clone(),
        &scores,
        familiar_quota(wanted, WAVE_FAMILIAR_PCT),
        limits,
        &[],
    );
    let picked_fresh = diversify_after(
        fresh,
        &scores,
        wanted - picked_known.len(),
        limits,
        &picked_known,
    );
    let picked: Vec<_> = picked_known.iter().chain(&picked_fresh).cloned().collect();
    picked_known.extend(diversify_after(
        known,
        &scores,
        wanted - picked.len(),
        limits,
        &picked,
    ));
    let ordered = interleave(picked_known, picked_fresh, 100 - WAVE_FAMILIAR_PCT);
    let strict = direction.trim_recent(ordered.clone());
    // Only soften the cross-boundary artist target on a small catalog;
    // eligibility, work identity and dislikes never relax.
    Ok(if strict.len() >= wanted {
        strict
    } else {
        ordered
    })
}
