use std::collections::HashSet;

use sqlx::SqliteConnection;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, WAVE_COOLDOWN_DAYS, WAVE_COOLDOWN_RELAX_DAYS,
    WAVE_FAMILIAR_PCT,
};
use crate::recommendations::pipeline::{self, diversify_after, Limits};
use crate::recommendations::selection::{familiar_quota, interleave, score_map};
use crate::recommendations::Candidate;

pub(super) async fn wave_batch(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    wanted: usize,
    seen: &HashSet<String>,
    now: i64,
) -> Result<Vec<Candidate>, AuthFailure> {
    let user = &account.user_id;
    let pool = pipeline::build_pool(db, user, Some(&account.device_id), now, seen).await?;
    let cooldown = pipeline::recent_issuances(db, user, "wave", WAVE_COOLDOWN_DAYS, now).await?;
    let relaxed =
        pipeline::recent_issuances(db, user, "wave", WAVE_COOLDOWN_RELAX_DAYS, now).await?;
    let eligible: Vec<_> = pool
        .candidates
        .iter()
        .filter(|c| !seen.contains(&c.id))
        .cloned()
        .collect();
    let eligible = pipeline::soft_candidates(&eligible, &cooldown, &relaxed, wanted);
    let scores = score_map(
        &pool,
        &eligible,
        user,
        "wave",
        now,
        pipeline::PersonalPolicy::Wave,
    );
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
    Ok(interleave(
        picked_known,
        picked_fresh,
        100 - WAVE_FAMILIAR_PCT,
    ))
}
