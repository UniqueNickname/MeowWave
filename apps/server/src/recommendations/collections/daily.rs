use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{insert_run, RunItem};
use crate::recommendations::config::{
    DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, DAILY_PER_ARTIST, DAILY_PER_RELEASE,
    PER_ARTIST_RELAX, PER_WORK,
};
use crate::recommendations::pipeline::{self, diversify_more, Limits, Pool, DAILY_TARGET};
use crate::recommendations::selection::{interleave, score_map};
use crate::recommendations::{Boost, Candidate};
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

pub(crate) async fn publish_daily(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &Pool,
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
    let mix = select(pool, &scores, &cooldown);
    let has_previous: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id = ? AND kind = 'daily_mix' AND state IN ('ready', 'partial'))",
    )
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    if mix.len() < pipeline::DAILY_MINIMUM && has_previous {
        return Ok(());
    }
    let state = match mix.len() {
        DAILY_TARGET => "ready",
        0 => "stale",
        _ => "partial",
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
        &mix.iter().map(RunItem::from).collect::<Vec<_>>(),
        now,
    )
    .await
}

fn select(
    pool: &Pool,
    scores: &HashMap<String, f64>,
    cooldown: &HashSet<String>,
) -> Vec<Candidate> {
    let mut selected = Vec::new();
    for (avoid_recent, artist) in [
        (true, DAILY_PER_ARTIST),
        (false, DAILY_PER_ARTIST),
        (false, PER_ARTIST_RELAX),
    ] {
        let limits = Limits {
            artist,
            release: DAILY_PER_RELEASE,
            work: PER_WORK,
        };
        let eligible: Vec<_> = pool
            .candidates
            .iter()
            .filter(|candidate| !avoid_recent || !cooldown.contains(&candidate.id))
            .cloned()
            .collect();
        let known_count = selected
            .iter()
            .filter(|candidate: &&Candidate| candidate.familiar)
            .count();
        let fresh_count = selected.len() - known_count;
        for (familiar, remaining) in [
            (true, DAILY_FAMILIAR.saturating_sub(known_count)),
            (false, DAILY_FRESH.saturating_sub(fresh_count)),
        ] {
            selected.extend(diversify_more(
                eligible
                    .iter()
                    .filter(|c| c.familiar == familiar)
                    .cloned()
                    .collect(),
                scores,
                remaining.min(DAILY_TARGET - selected.len()),
                limits,
                None,
                pool,
                &selected,
            ));
        }
        selected.extend(diversify_more(
            eligible,
            scores,
            DAILY_TARGET - selected.len(),
            limits,
            None,
            pool,
            &selected,
        ));
        if selected.len() == DAILY_TARGET {
            break;
        }
    }
    let (known, fresh) = selected
        .into_iter()
        .partition(|candidate| candidate.familiar);
    separate_artists(interleave(known, fresh, 100 - DAILY_FAMILIAR_PCT))
}

fn separate_artists(mut candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut ordered: Vec<Candidate> = Vec::with_capacity(candidates.len());
    while !candidates.is_empty() {
        let mut counts = HashMap::new();
        for candidate in &candidates {
            for artist in &candidate.artists {
                *counts.entry(artist).or_insert(0) += 1;
            }
        }
        let needs_separator = |candidate: &Candidate| {
            candidate.artists.iter().any(|artist| {
                counts.get(artist).copied().unwrap_or_default() * 2 > candidates.len()
            })
        };
        let mut compatible = candidates.iter().enumerate().filter(|(_, candidate)| {
            ordered.last().is_none_or(|last| {
                !candidate
                    .artists
                    .iter()
                    .any(|artist| last.artists.contains(artist))
            })
        });
        let Some(first) = compatible.next() else {
            break;
        };
        let next = if needs_separator(first.1) {
            first.0
        } else {
            compatible
                .find(|(_, candidate)| needs_separator(candidate))
                .map_or(first.0, |(i, _)| i)
        };
        ordered.push(candidates.remove(next));
    }
    ordered
}
