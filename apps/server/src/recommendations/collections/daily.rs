use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{insert_run, RunItem};
use crate::recommendations::config::{
    DAILY_FAMILIAR, DAILY_FAMILIAR_PCT, DAILY_FRESH, DAILY_PER_ARTIST, DAILY_PER_RELEASE,
    PER_ARTIST_RELAX, PER_WORK,
};
use crate::recommendations::pipeline::{self, diversify_more, Limits, Pool, DAILY_TARGET};
use crate::recommendations::selection::{interleave, score_map};
use crate::recommendations::Candidate;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

pub(super) async fn current_run(
    db: &mut SqliteConnection,
    user: &str,
    slot: &str,
    now: i64,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs run
         WHERE run.user_id = ?1 AND run.kind = 'daily_mix' AND run.slot = ?2 AND run.config_version = ?3
           AND (run.published_at > ?5 OR EXISTS (
               SELECT 1 FROM recommendation_run_items i WHERE i.run_id = run.id))
           AND ((NOT EXISTS (SELECT 1 FROM recordings r
                     WHERE r.merged_to IS NULL AND r.added_at > run.published_at)
                 AND NOT EXISTS (SELECT 1 FROM recommendation_recording_hints h
                     WHERE h.observed_at > run.published_at AND EXISTS (
                         SELECT 1 FROM likes l WHERE l.user_id = ?1
                           AND l.entity_id = h.recording_id AND l.active = 1)))
                OR (SELECT count(*) FROM recommendation_run_items i WHERE i.run_id = run.id
                     AND NOT EXISTS (SELECT 1 FROM device_availability a
                         JOIN devices d ON d.user_id = a.user_id AND d.id = a.device_id
                         WHERE a.user_id = ?1 AND a.recording_id = i.recording_id
                           AND a.state = 'available' AND d.revoked_at IS NULL)
                     AND NOT EXISTS (SELECT 1 FROM likes l
                         WHERE l.user_id = ?1 AND l.entity_id = i.recording_id AND l.active = 1)
                     AND NOT EXISTS (SELECT 1 FROM playback_attempts p
                         WHERE p.user_id = ?1 AND p.recording_id = i.recording_id
                           AND p.qualified = 1 AND p.terminal IS NOT 'skip')) >= ?4))",
    )
    .bind(user)
    .bind(slot)
    .bind(pipeline::CONFIG_VERSION)
    .bind(DAILY_FRESH as i64)
    .bind(now - 900_000)
    .fetch_one(db)
    .await?)
}

pub(crate) async fn publish_daily(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let replacing =
        super::storage::has_run(transaction, &account.user_id, "daily_mix", slot, None).await?;
    let cooldown = if replacing {
        HashSet::new()
    } else {
        pipeline::recent_run_ids(transaction, &account.user_id, "daily_mix", 3).await?
    };
    let scores = score_map(pool, &pool.candidates, &account.user_id, slot, now);
    let mix = select(pool, &scores, &cooldown);
    let has_previous: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id = ? AND kind = 'daily_mix' AND state IN ('ready', 'partial'))",
    )
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let has_discovery = mix.iter().any(|c| !c.familiar && !c.downloaded);
    if has_previous
        && (mix.is_empty() || (!replacing && mix.len() < pipeline::DAILY_MINIMUM && !has_discovery))
    {
        return Ok(());
    }
    if replacing {
        sqlx::query(
            "DELETE FROM recommendation_runs WHERE user_id = ? AND kind = 'daily_mix' AND slot = ?",
        )
        .bind(&account.user_id)
        .bind(slot)
        .execute(&mut *transaction)
        .await?;
    }
    let state = match mix.len() {
        DAILY_TARGET => "ready",
        0 => "stale",
        _ => "partial",
    };
    let familiar_count = mix.iter().filter(|candidate| candidate.familiar).count();
    let title_vars = serde_json::json!({
        "familiar_count": familiar_count,
        "new_count": mix.len() - familiar_count,
    });
    insert_run(
        transaction,
        account,
        pool,
        "daily_mix",
        slot,
        None,
        Some(title_vars),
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
        type Segment = (bool, fn(&Candidate) -> bool, usize);
        let segments: [Segment; 4] = [
            (true, |candidate| candidate.liked, DAILY_FAMILIAR),
            (false, |candidate| !candidate.downloaded, DAILY_FRESH),
            (true, |_| true, DAILY_FAMILIAR),
            (false, |_| true, DAILY_FRESH),
        ];
        for (familiar, eligible_in_segment, quota) in segments {
            let used = selected
                .iter()
                .filter(|candidate: &&Candidate| candidate.familiar == familiar)
                .count();
            let remaining = quota.saturating_sub(used);
            selected.extend(diversify_more(
                eligible
                    .iter()
                    .filter(|c| c.familiar == familiar && eligible_in_segment(c))
                    .cloned()
                    .collect(),
                scores,
                remaining.min(DAILY_TARGET - selected.len()),
                limits,
                &selected,
            ));
        }
        selected.extend(diversify_more(
            eligible,
            scores,
            DAILY_TARGET - selected.len(),
            limits,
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
