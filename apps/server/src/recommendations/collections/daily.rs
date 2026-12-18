use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::{PreparedRun, RunItem};
use crate::recommendations::config::{
    MixOptions, DAILY_PER_ARTIST, DAILY_PER_RELEASE, PER_ARTIST_RELAX,
};
use crate::recommendations::pipeline::{self, diversify_more, Calibration, Limits, Pool};
use crate::recommendations::selection::{familiar_quota, interleave, jitter};
use crate::recommendations::Candidate;
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

pub(crate) async fn prepare_daily(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &Pool,
    slot: &str,
    now: i64,
) -> Result<Option<PreparedRun>, AuthFailure> {
    let cooldown = pipeline::recent_run_ids(transaction, &account.user_id, "daily_mix", 3).await?;
    let options = MixOptions::configured();
    let related = related_candidates(transaction, pool).await?;
    let mix = select(
        pool,
        &account.user_id,
        slot,
        now,
        &cooldown,
        &related,
        options,
    );
    if mix.len() < options.size.min(pipeline::DAILY_MINIMUM)
        && super::storage::has_healthy_run(transaction, &account.user_id, "daily_mix").await?
    {
        return Ok(None);
    }
    let state = match mix.len() {
        len if len == options.size => "ready",
        0 => "stale",
        _ => "partial",
    };
    let familiar_count = mix.iter().filter(|candidate| candidate.familiar).count();
    let title_vars = serde_json::json!({
        "familiar_count": familiar_count,
        "new_count": mix.len() - familiar_count,
    });
    Ok(Some(PreparedRun {
        kind: "daily_mix",
        slot: slot.into(),
        template_id: None,
        title_vars: Some(title_vars),
        state,
        profile_version: pool.profile_version,
        policy: Some(serde_json::json!({
            "size": options.size,
            "familiar_pct": options.familiar_pct
        })),
        items: mix.iter().map(RunItem::from).collect(),
    }))
}

async fn related_candidates(
    db: &mut SqliteConnection,
    pool: &Pool,
) -> Result<HashSet<String>, AuthFailure> {
    let json = |ids: Vec<&str>| serde_json::to_string(&ids).map_err(|_| AuthFailure::Unavailable);
    // Use only already-stored edges from known seeds, never name equality or
    // a provider request. Bound this read by the candidates in the shared pool.
    let answer = sqlx::query_scalar(
        "WITH artists AS MATERIALIZED (
            SELECT e.related_artist_id FROM json_each(?1) j
            JOIN recommendation_artist_relations e ON e.artist_id=j.value
            GROUP BY e.related_artist_id ORDER BY e.related_artist_id LIMIT 200
         ), tracks AS MATERIALIZED (
            SELECT e.candidate_id FROM json_each(?2) j
            JOIN recommendation_track_relations e ON e.seed_id=j.value
            GROUP BY e.candidate_id ORDER BY min(e.position),e.candidate_id LIMIT 200
         )
         SELECT j.value FROM json_each(?3) j
         WHERE EXISTS(SELECT 1 FROM tracks t WHERE t.candidate_id=j.value)
            OR EXISTS(SELECT 1 FROM recommendation_credits c JOIN artists a ON c.artist_id=a.related_artist_id
                      WHERE c.recording_id=j.value AND c.role='credited')"
    )
    .bind(json(pool.taste_artist_seeds())?)
    .bind(json(pool.candidates.iter().filter(|c| c.familiar)
        .map(|c| c.id.as_str()).collect())?)
    .bind(json(pool.candidates.iter().map(|c| c.id.as_str()).collect())?)
    .fetch_all(db).await?;
    Ok(answer.into_iter().collect())
}

fn select(
    pool: &Pool,
    user: &str,
    slot: &str,
    now: i64,
    cooldown: &HashSet<String>,
    related: &HashSet<String>,
    options: MixOptions,
) -> Vec<Candidate> {
    let calibration = Calibration::measure(&pool.candidates, None);
    let eligible: Vec<_> = pool
        .candidates
        .iter()
        .filter(|item| pool.daily_relevance(item, &calibration, related.contains(&item.id)))
        .cloned()
        .collect();
    let scores = eligible
        .iter()
        .map(|item| {
            let cooldown_penalty = if cooldown.contains(&item.id) {
                0.06
            } else {
                0.0
            };
            (
                item.id.clone(),
                pool.daily_score(item, now, &calibration) - cooldown_penalty
                    + jitter(user, slot, item),
            )
        })
        .collect();
    let known = familiar_quota(options.size, options.familiar_pct);
    let mut selected = Vec::new();
    for artist in [DAILY_PER_ARTIST, PER_ARTIST_RELAX] {
        let limits = Limits {
            artist,
            release: DAILY_PER_RELEASE,
            work: 1,
        };
        for (familiar, quota) in [(true, known), (false, options.size - known)] {
            let used = selected
                .iter()
                .filter(|item: &&Candidate| item.familiar == familiar)
                .count();
            selected.extend(diversify_more(
                eligible
                    .iter()
                    .filter(|item| item.familiar == familiar)
                    .cloned()
                    .collect(),
                &scores,
                quota.saturating_sub(used),
                limits,
                &selected,
            ));
        }
        if selected.len() == options.size {
            break;
        }
    }
    selected.extend(diversify_more(
        eligible,
        &scores,
        options.size - selected.len(),
        Limits {
            artist: PER_ARTIST_RELAX,
            release: DAILY_PER_RELEASE,
            work: 1,
        },
        &selected,
    ));
    let (known, fresh) = selected
        .into_iter()
        .partition(|candidate| candidate.familiar);
    separate_artists(interleave(known, fresh, 100 - options.familiar_pct))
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
