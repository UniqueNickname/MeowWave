use std::collections::{HashMap, HashSet, VecDeque};

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, RADIO_FAMILIAR_PCT, RADIO_HEARD_MS, RADIO_HEARD_RELAX_MS,
};
use crate::recommendations::models::SeedKind;
use crate::recommendations::pipeline::{self, diversify_after, Limits};
use crate::recommendations::selection::{familiar_quota, interleave, jitter};
use crate::recommendations::Candidate;

pub(super) async fn select(
    db: &mut SqliteConnection,
    user: &str,
    kind: SeedKind,
    seed: &str,
    limit: usize,
    now: i64,
    history: (i64, &HashSet<String>),
) -> Result<Vec<Candidate>, AuthFailure> {
    // A station is shared by its owner's devices. The local availability of
    // the device opening it cannot change the station's membership or order.
    let pool = pipeline::build_radio_pool(db, user, None, now, kind, seed, &HashSet::new()).await?;
    let candidates = &pool.candidates;
    let calibration = pool.station_calibration(candidates);
    let (revision, previous) = history;
    let salt = if revision == 1 {
        seed.to_owned()
    } else {
        format!("{seed}:{revision}")
    };
    let scores: HashMap<_, _> = candidates
        .iter()
        .filter_map(|candidate| {
            let relevance = pool.radio_relevance(candidate, &calibration)?;
            Some((
                candidate.id.clone(),
                pool.station_score(candidate, now, relevance) + jitter(user, &salt, candidate)
                    - if candidate.id != seed && previous.contains(&candidate.id) {
                        0.025
                    } else {
                        0.0
                    },
            ))
        })
        .collect();
    let has_acoustic = candidates.iter().any(|candidate| {
        candidate.id != seed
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
            if !calibration.supported(c) && c.id != seed {
                pool.explain_radio_fallback(&mut candidate);
            }
            candidate
        })
        .collect();
    let mut heard = pipeline::recently_heard(db, user, RADIO_HEARD_MS, now).await?;
    let mut relaxed = pipeline::recently_heard(db, user, RADIO_HEARD_RELAX_MS, now).await?;
    let mut prefix = Vec::new();
    if matches!(kind, SeedKind::Recording) {
        heard.remove(seed);
        relaxed.remove(seed);
        if let Some(seed) = candidates.iter().find(|c| c.id == seed) {
            prefix.push(seed.clone());
        }
    }
    let mut eligible = pipeline::soft_candidates(&admissible, &heard, &relaxed, limit);
    let limits = Limits {
        artist: PER_ARTIST,
        release: PER_RELEASE,
        work: PER_WORK,
    };
    let (_, overrides) = crate::recommendations::settings::read(db).await?;
    let familiar_pct = overrides.map_or(RADIO_FAMILIAR_PCT, |p| usize::from(p.radio_familiar_pct));
    let known_goal = familiar_quota(limit, familiar_pct);
    {
        let (main, other): (Vec<_>, Vec<_>) =
            eligible.into_iter().partition(|c| pool.is_seed_artist(c));
        if matches!(kind, SeedKind::Artist) {
            let opening_pair =
                diversify_after(main.clone(), &scores, limit.min(2), limits, &prefix);
            prefix.extend(opening_pair);
        }
        let max_main: usize = if matches!(kind, SeedKind::Artist) {
            3
        } else {
            2
        };
        let main_in_prefix = prefix.iter().filter(|c| pool.is_seed_artist(c)).count();
        let main_limit = max_main
            .saturating_sub(main_in_prefix)
            .max(limit.saturating_sub(other.len() + prefix.len()));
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
    let wanted = limit - prefix.len();
    let known_limit = known_goal.saturating_sub(used_known).min(wanted);
    let (known, fresh): (Vec<_>, Vec<_>) = eligible.into_iter().partition(|c| c.familiar);
    let picked_known = diversify_after(known.clone(), &scores, known_limit, limits, &prefix);
    let mut selected: Vec<_> = prefix.iter().chain(&picked_known).cloned().collect();
    // A track can be unfamiliar but already downloaded. Prefer discovery
    // within the fresh quota, then fall back to the remaining fresh catalog.
    let mut picked_fresh = diversify_after(
        fresh.iter().filter(|c| !c.downloaded).cloned().collect(),
        &scores,
        limit - selected.len(),
        limits,
        &selected,
    );
    let previous: Vec<_> = selected.iter().chain(&picked_fresh).cloned().collect();
    picked_fresh.extend(diversify_after(
        fresh,
        &scores,
        limit - previous.len(),
        limits,
        &previous,
    ));
    selected.extend(picked_fresh.iter().cloned());
    let mut picked_known = picked_known;
    picked_known.extend(diversify_after(
        known,
        &scores,
        limit - selected.len(),
        limits,
        &selected,
    ));
    let pinned = prefix.len();
    let tail = interleave(picked_known, picked_fresh, 100 - familiar_pct);
    if has_acoustic {
        push_coherent(&mut prefix, tail, &scores);
    } else {
        prefix.extend(tail);
    }
    // Keep the seed/opening artists pinned. Reorder only the already
    // admissible selection: a relevance pass must not bury discovery.
    let tail = prefix.split_off(pinned);
    let opening_run = prefix.iter().rev().take_while(|c| !is_discovery(c)).count();
    prefix.extend(balance_discovery(tail, opening_run, is_discovery));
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

fn is_discovery(candidate: &Candidate) -> bool {
    !candidate.familiar && !candidate.downloaded
}

fn balance_discovery<T>(
    ordered: Vec<T>,
    mut familiar_run: usize,
    discovery: impl Fn(&T) -> bool,
) -> Vec<T> {
    let mut ordered = VecDeque::from(ordered);
    let mut out = Vec::with_capacity(ordered.len());
    while let Some(item) = ordered.pop_front() {
        if discovery(&item) {
            familiar_run = 0;
        } else if familiar_run >= 2 {
            if let Some(next) = ordered
                .iter()
                .position(&discovery)
                .and_then(|index| ordered.remove(index))
            {
                out.push(next);
                ordered.push_front(item);
                familiar_run = 0;
                continue;
            }
        }
        familiar_run += usize::from(!discovery(&item));
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::balance_discovery;

    #[test]
    fn surfaces_new_tracks_without_changing_snapshot_membership() {
        let input = (1..=14).collect::<Vec<_>>();
        // Closest 12 familiar/downloaded tracks ranked ahead of two discoveries.
        let output = balance_discovery(input.clone(), 1, |x| *x > 12);
        assert_eq!(&output[..6], &[1, 13, 2, 3, 14, 4]);
        assert_eq!(
            output.into_iter().filter(|x| *x <= 12).collect::<Vec<_>>(),
            input[..12]
        );
    }

    #[test]
    fn keeps_the_existing_order_if_no_discoveries_are_eligible() {
        assert_eq!(balance_discovery(vec![3, 1, 2], 2, |_| false), [3, 1, 2]);
    }
}
