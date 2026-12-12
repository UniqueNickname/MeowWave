//! Deterministic ordering, greedy diversity and soft exclusion windows.

use std::collections::{HashMap, HashSet};

use sha2::{Digest, Sha256};

use super::{score_cmp, Candidate, Pool};

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    pub(crate) artist: usize,
    pub(crate) release: usize,
    pub(crate) work: usize,
}

// Детерминированный seed-хеш владельца, слота и записи: устойчивый порядок
// золотого сечения при равных весах (стабильные заголовки между запусками).
pub(crate) fn seed_hash(user: &str, slot: &str, id: &str) -> [u8; 32] {
    let digest = Sha256::digest(format!("meowwave/rec-seed/{user}/{slot}/{id}").as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

// Жадный отбор с коррекцией разнообразия score' = score - .18*max(sim_to_selected)
// по формуле [RECOMMENDATIONS.md]: берём лучший по скорректированному весу,
// при невыполнении лимитов — следующий кандидат, лимиты ослабляются по очереди.
#[allow(clippy::too_many_arguments)]
pub(crate) fn diversify(
    candidates: Vec<Candidate>,
    scores: &HashMap<String, f64>,
    limit: usize,
    per_artist: usize,
    per_release: usize,
    per_work: usize,
    seed: Option<&str>,
    pool: &Pool,
) -> Vec<Candidate> {
    diversify_after(
        candidates,
        scores,
        limit,
        Limits {
            artist: per_artist,
            release: per_release,
            work: per_work,
        },
        seed,
        pool,
        &[],
    )
}

pub(crate) fn diversify_after(
    candidates: Vec<Candidate>,
    scores: &HashMap<String, f64>,
    limit: usize,
    limits: Limits,
    seed: Option<&str>,
    pool: &Pool,
    previous: &[Candidate],
) -> Vec<Candidate> {
    let mut selected = previous.to_vec();
    let target = limit + previous.len();
    for (artist, release) in [
        (limits.artist, limits.release),
        (limits.artist, usize::MAX),
        (usize::MAX, usize::MAX),
    ] {
        selected.extend(diversify_more(
            candidates.clone(),
            scores,
            target - selected.len(),
            Limits {
                artist,
                release,
                work: limits.work,
            },
            seed,
            pool,
            &selected,
        ));
        if selected.len() >= target {
            break;
        }
    }
    selected.split_off(previous.len())
}

pub(crate) fn diversify_more(
    mut candidates: Vec<Candidate>,
    scores: &HashMap<String, f64>,
    limit: usize,
    limits: Limits,
    seed: Option<&str>,
    pool: &Pool,
    previous: &[Candidate],
) -> Vec<Candidate> {
    if limit == 0 {
        return Vec::new();
    }
    let previous_ids: HashSet<_> = previous
        .iter()
        .map(|candidate| candidate.id.as_str())
        .collect();
    candidates.retain(|candidate| !previous_ids.contains(candidate.id.as_str()));
    candidates.sort_by(|a, b| {
        score_cmp(
            &scores.get(&a.id).copied().unwrap_or(0.0),
            &scores.get(&b.id).copied().unwrap_or(0.0),
        )
        .then_with(|| a.id.cmp(&b.id))
    });
    let mut similarities: Vec<f64> = candidates
        .iter()
        .map(|candidate| {
            previous
                .iter()
                .map(|other| Pool::similarity(candidate, other))
                .fold(pool.seed_similarity(seed, candidate).max(0.0), f64::max)
        })
        .collect();
    let mut selected: Vec<Candidate> = Vec::with_capacity(limit.min(candidates.len()));
    let mut artists: HashMap<String, usize> = HashMap::new();
    let mut releases: HashMap<String, usize> = HashMap::new();
    let mut works: HashMap<String, usize> = HashMap::new();
    for candidate in previous {
        for artist in &candidate.artists {
            *artists.entry(artist.clone()).or_insert(0) += 1;
        }
        if let Some(release) = release(candidate) {
            *releases.entry(release.clone()).or_insert(0) += 1;
        }
        *works.entry(candidate.work_id.clone()).or_insert(0) += 1;
    }
    while selected.len() < limit {
        let mut best: Option<(usize, f64)> = None;
        for (index, candidate) in candidates.iter().enumerate() {
            if candidate
                .artists
                .iter()
                .any(|artist| artists.get(artist).copied().unwrap_or(0) >= limits.artist)
            {
                continue;
            }
            if release(candidate).is_some_and(|release| {
                releases.get(release).copied().unwrap_or(0) >= limits.release
            }) {
                continue;
            }
            if works.get(&candidate.work_id).copied().unwrap_or(0) >= limits.work {
                continue;
            }
            let similarity = similarities[index];
            let adjusted = scores.get(&candidate.id).copied().unwrap_or(0.0) - 0.18 * similarity;
            if best.is_none_or(|(_, current)| adjusted > current) {
                best = Some((index, adjusted));
            }
        }
        let Some((pick, _)) = best else {
            break;
        };
        let candidate = candidates.remove(pick);
        similarities.remove(pick);
        for (remaining, similarity) in candidates.iter().zip(&mut similarities) {
            *similarity = similarity.max(Pool::similarity(remaining, &candidate));
        }
        for artist in &candidate.artists {
            *artists.entry(artist.clone()).or_insert(0) += 1;
        }
        if let Some(release) = release(&candidate) {
            *releases.entry(release.clone()).or_insert(0) += 1;
        }
        *works.entry(candidate.work_id.clone()).or_insert(0) += 1;
        selected.push(candidate);
    }
    selected
}

fn release(candidate: &Candidate) -> Option<&String> {
    candidate
        .release_group_id
        .as_ref()
        .or(candidate.release_id.as_ref())
}

// Мягкое временное исключение (RADIO.md, MY_WAVE.md): строгое окно действует,
// только если остальных кандидатов хватает на батч; иначе применяется суженное
// окно, затем исключение снимается. Жёсткая политика (канон сессии, доступность)
// ослаблению не подлежит.
pub(crate) fn soft_candidates(
    candidates: &[Candidate],
    excluded: &HashSet<String>,
    relaxed: &HashSet<String>,
    wanted: usize,
) -> Vec<Candidate> {
    let strict: Vec<Candidate> = candidates
        .iter()
        .filter(|candidate| !excluded.contains(&candidate.id))
        .cloned()
        .collect();
    if strict.len() >= wanted {
        return strict;
    }
    let narrowed: Vec<Candidate> = candidates
        .iter()
        .filter(|candidate| !relaxed.contains(&candidate.id))
        .cloned()
        .collect();
    if narrowed.len() >= wanted {
        return narrowed;
    }
    candidates.to_vec()
}
