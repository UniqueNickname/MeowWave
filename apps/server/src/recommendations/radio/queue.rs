use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, RADIO_FAMILIAR_PCT, RADIO_HEARD_MS, RADIO_HEARD_RELAX_MS,
};
use crate::recommendations::models::SeedKind;
use crate::recommendations::pipeline::{self, diversify_after, Limits};
use crate::recommendations::selection::{familiar_quota, interleave, jitter};
use crate::recommendations::Candidate;

pub(crate) struct RadioBatch<'a> {
    pub(crate) user: &'a str,
    pub(crate) device: Option<&'a str>,
    pub(crate) kind: SeedKind,
    pub(crate) seed: &'a str,
    pub(crate) opening: bool,
    pub(crate) seen: &'a HashSet<String>,
    pub(crate) limit: usize,
    pub(crate) now: i64,
}

pub(crate) async fn radio_batch(
    db: &mut SqliteConnection,
    request: RadioBatch<'_>,
) -> Result<Vec<Candidate>, AuthFailure> {
    let history = if request.seen.is_empty() {
        HashSet::new()
    } else {
        canonical_history(db, request.seen).await?
    };
    let pool = pipeline::build_radio_pool(
        db,
        request.user,
        request.device,
        request.now,
        request.kind,
        request.seed,
        &history,
    )
    .await?;
    let candidates: Vec<_> = pool
        .candidates
        .iter()
        .filter(|c| !request.seen.contains(&c.id) && !history.contains(&c.id))
        .cloned()
        .collect();
    let calibration = pool.station_calibration(&candidates);
    let scores: HashMap<_, _> = candidates
        .iter()
        .filter_map(|candidate| {
            let relevance = pool.radio_relevance(candidate, &calibration)?;
            Some((
                candidate.id.clone(),
                pool.station_score(candidate, request.now, relevance)
                    + jitter(request.user, request.seed, candidate),
            ))
        })
        .collect();
    let has_acoustic = candidates.iter().any(|candidate| {
        candidate.id != request.seed
            && scores.contains_key(&candidate.id)
            && calibration.supported(candidate)
    });
    // Hard relevance exclusions are applied before either relaxation, quota
    // or diversity. None of those steps can reintroduce excluded candidates.
    let admissible: Vec<_> = candidates
        .iter()
        .filter(|c| scores.contains_key(&c.id))
        .map(|c| {
            let mut candidate = c.clone();
            if !calibration.supported(c) && c.id != request.seed {
                pool.explain_radio_fallback(&mut candidate);
            }
            candidate
        })
        .collect();
    let mut heard = pipeline::recently_heard(db, request.user, RADIO_HEARD_MS, request.now).await?;
    let mut relaxed =
        pipeline::recently_heard(db, request.user, RADIO_HEARD_RELAX_MS, request.now).await?;
    let mut prefix = Vec::new();
    if matches!(request.kind, SeedKind::Recording) && request.opening {
        heard.remove(request.seed);
        relaxed.remove(request.seed);
        if let Some(seed) = candidates.iter().find(|c| c.id == request.seed) {
            prefix.push(seed.clone());
        }
    }
    let mut eligible = pipeline::soft_candidates(&admissible, &heard, &relaxed, request.limit);
    let limits = Limits {
        artist: PER_ARTIST,
        release: PER_RELEASE,
        work: PER_WORK,
    };
    let known_goal = familiar_quota(request.limit, RADIO_FAMILIAR_PCT);
    if request.opening {
        let (main, other): (Vec<_>, Vec<_>) =
            eligible.into_iter().partition(|c| pool.is_seed_artist(c));
        if matches!(request.kind, SeedKind::Artist) {
            let opening_pair = diversify_after(main.clone(), &scores, 2, limits, &prefix);
            prefix.extend(opening_pair);
        }
        let max_main: usize = if matches!(request.kind, SeedKind::Artist) {
            3
        } else {
            2
        };
        let main_in_prefix = prefix.iter().filter(|c| pool.is_seed_artist(c)).count();
        let main_limit = max_main
            .saturating_sub(main_in_prefix)
            .max(request.limit.saturating_sub(other.len() + prefix.len()));
        let other_known = other.iter().chain(&prefix).filter(|c| c.familiar).count();
        let reserve = known_goal.saturating_sub(other_known).min(main_limit);
        let mut more = diversify_after(
            main.iter().filter(|c| c.familiar).cloned().collect(),
            &scores,
            reserve,
            limits,
            &prefix,
        );
        let previous: Vec<_> = prefix.iter().chain(&more).cloned().collect();
        more.extend(diversify_after(
            main,
            &scores,
            main_limit - more.len(),
            limits,
            &previous,
        ));
        eligible = other.into_iter().chain(more).collect();
    }
    let used_known = prefix.iter().filter(|c| c.familiar).count();
    let wanted = request.limit - prefix.len();
    let known_limit = known_goal.saturating_sub(used_known).min(wanted);
    let (known, fresh): (Vec<_>, Vec<_>) = eligible.into_iter().partition(|c| c.familiar);
    let picked_known = diversify_after(known.clone(), &scores, known_limit, limits, &prefix);
    let mut selected: Vec<_> = prefix.iter().chain(&picked_known).cloned().collect();
    // A track can be unfamiliar but already downloaded. Prefer discovery
    // within the fresh quota, then fall back to the remaining fresh catalog.
    let mut picked_fresh = diversify_after(
        fresh.iter().filter(|c| !c.downloaded).cloned().collect(),
        &scores,
        request.limit - selected.len(),
        limits,
        &selected,
    );
    let previous: Vec<_> = selected.iter().chain(&picked_fresh).cloned().collect();
    picked_fresh.extend(diversify_after(
        fresh,
        &scores,
        request.limit - previous.len(),
        limits,
        &previous,
    ));
    selected.extend(picked_fresh.iter().cloned());
    let mut picked_known = picked_known;
    picked_known.extend(diversify_after(
        known,
        &scores,
        request.limit - selected.len(),
        limits,
        &selected,
    ));
    let tail = interleave(picked_known, picked_fresh, 100 - RADIO_FAMILIAR_PCT);
    if has_acoustic {
        push_coherent(&mut prefix, tail, &scores);
    } else {
        prefix.extend(tail);
    }
    // Do not turn a seed-specific station into the same generic library
    // shuffle when its external and related candidates run out.
    eprintln!(
        "Recommendation radio: seed={}, candidates={}, selected={}, not_downloaded={}",
        request.seed,
        candidates.len(),
        prefix.len(),
        prefix
            .iter()
            .filter(|candidate| !candidate.downloaded)
            .count()
    );
    Ok(prefix)
}

fn push_coherent(
    prefix: &mut Vec<Candidate>,
    mut tail: Vec<Candidate>,
    scores: &HashMap<String, f64>,
) {
    while !tail.is_empty() {
        let adjusted = |candidate: &Candidate| {
            let transition = prefix
                .last()
                .map_or(0.0, |last| pipeline::Pool::similarity(last, candidate));
            scores.get(&candidate.id).copied().unwrap_or(0.0) + 0.07 * transition
        };
        let best = tail
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                adjusted(a)
                    .total_cmp(&adjusted(b))
                    .then_with(|| b.id.cmp(&a.id))
            })
            .map_or(0, |(i, _)| i);
        prefix.push(tail.remove(best));
    }
}

async fn canonical_history(
    db: &mut SqliteConnection,
    seen: &HashSet<String>,
) -> Result<HashSet<String>, AuthFailure> {
    let ids = serde_json::to_string(seen).map_err(|_| AuthFailure::Unavailable)?;
    let canonical: Vec<String> = sqlx::query_scalar(
        "WITH RECURSIVE resolved(id) AS (
            SELECT value FROM json_each(?)
            UNION
            SELECT r.merged_to FROM recordings r JOIN resolved c ON c.id = r.id WHERE r.merged_to IS NOT NULL
         )
         SELECT id FROM resolved",
    )
    .bind(ids).fetch_all(db).await?;
    Ok(canonical.into_iter().collect())
}
