use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::insert_run;
use crate::recommendations::config::{
    DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, PER_ARTIST, PER_ARTIST_RELAX, PER_RELEASE,
    PER_WORK,
};
use crate::recommendations::pipeline;
use crate::recommendations::selection::{interleave, score_map};
use crate::recommendations::{Boost, Candidate};
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(crate) async fn publish_daily(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let cooldown = pipeline::recent_run_ids(transaction, &account.user_id, "daily_mix", 3).await?;
    let scores = score_map(
        pool,
        &pool.candidates,
        &account.user_id,
        slot,
        now,
        Boost::default(),
    );
    let mut familiar = Vec::new();
    let mut fresh = Vec::new();
    for candidate in &pool.candidates {
        if candidate.familiar {
            familiar.push(candidate.clone());
        } else {
            fresh.push(candidate.clone());
        }
    }
    // Отказ от записей последних дневных миксов действует, только если
    // остальных кандидатов хватает на полную цель.
    if familiar.len() + fresh.len() >= pipeline::DAILY_TARGET {
        familiar.retain(|candidate| !cooldown.contains(&candidate.id));
        fresh.retain(|candidate| !cooldown.contains(&candidate.id));
    }
    let known = pipeline::diversify(
        familiar,
        &scores,
        DAILY_FAMILIAR,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let mut taken: HashSet<&str> = known.iter().map(|c| c.id.as_str()).collect();
    let mut discovery = pipeline::diversify_after(
        fresh
            .into_iter()
            .filter(|c| !taken.contains(c.id.as_str()))
            .collect(),
        &scores,
        DAILY_FRESH,
        pipeline::Limits {
            artist: PER_ARTIST,
            release: PER_RELEASE,
            work: PER_WORK,
        },
        None,
        pool,
        &known,
    );
    // Недобор одной половины квоты 30/20 добирается остатком всего пула.
    if known.len() + discovery.len() < pipeline::DAILY_TARGET {
        taken.extend(discovery.iter().map(|c| c.id.as_str()));
        let rest: Vec<Candidate> = pool
            .candidates
            .iter()
            .filter(|c| !taken.contains(c.id.as_str()))
            .cloned()
            .collect();
        let extra = pipeline::DAILY_TARGET - known.len() - discovery.len();
        // Недобор ослабляет мягкие ограничения: отказ прошлых миксов уже снят
        // выше, лимит артиста поднимается до 4 (DAILY_MIX.md).
        let previous: Vec<_> = known.iter().chain(&discovery).cloned().collect();
        discovery.extend(pipeline::diversify_after(
            rest,
            &scores,
            extra,
            pipeline::Limits {
                artist: PER_ARTIST_RELAX,
                release: PER_RELEASE,
                work: PER_WORK,
            },
            None,
            pool,
            &previous,
        ));
    }
    let mix = interleave(known, discovery, 100 - DAILY_FAMILIAR_PCT);
    let state = if mix.len() >= pipeline::DAILY_TARGET {
        "ready"
    } else if mix.len() >= pipeline::DAILY_MINIMUM {
        "partial"
    } else {
        "stale"
    };
    insert_run(
        transaction,
        account,
        pool,
        "daily_mix",
        slot,
        None,
        None,
        state,
        &mix,
        now,
    )
    .await
}
