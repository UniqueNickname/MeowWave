// Вес с устойчивым jitter по хешу владельца, слота и записи: при равных
// признаках порядок кандидатов стабилен между запусками и не зависит от
// порядка выборки из базы.

use super::pipeline;
use super::{Boost, Candidate};
use std::collections::HashMap;

fn jittered(
    pool: &pipeline::Pool,
    candidate: &Candidate,
    user: &str,
    slot: &str,
    now: i64,
    boost: Boost,
) -> f64 {
    let base = pool.score(candidate, now, boost);
    let hash = pipeline::seed_hash(user, slot, &candidate.id);
    let jitter = f64::from(u16::from_be_bytes([hash[0], hash[1]])) / f64::from(u16::MAX) * 1e-3;
    base + jitter
}

pub(crate) fn score_map(
    pool: &pipeline::Pool,
    candidates: &[Candidate],
    user: &str,
    slot: &str,
    now: i64,
    boost: Boost,
) -> HashMap<String, f64> {
    candidates
        .iter()
        .map(|candidate| {
            (
                candidate.id.clone(),
                jittered(pool, candidate, user, slot, now, boost),
            )
        })
        .collect()
}
// Знакомые и новые записи чередуются по конфигурируемой доле новых (ADR-15):
// аккумулятор выдаёт новую позицию, когда накопленная доля пересекает процент
// (алгоритм Брезенхэма). При fresh_pct = 40 ритм совпадает с прежним 3:2.
// Пустой сегмент заполняется другим (MY_WAVE.md).
pub(crate) fn interleave(
    known: Vec<Candidate>,
    fresh: Vec<Candidate>,
    fresh_pct: usize,
) -> Vec<Candidate> {
    let mut out = Vec::with_capacity(known.len() + fresh.len());
    let (mut k, mut f) = (0usize, 0usize);
    let mut err: i64 = 0;
    while k < known.len() || f < fresh.len() {
        err += fresh_pct as i64;
        let want_fresh = if f >= fresh.len() {
            false
        } else if k >= known.len() {
            true
        } else {
            err >= 100
        };
        if want_fresh {
            out.push(fresh[f].clone());
            f += 1;
            err -= 100;
        } else {
            out.push(known[k].clone());
            k += 1;
        }
    }
    out
}

// Квота знакомых при округлении до ближайшего целого (ADR-15).
pub(crate) fn familiar_quota(wanted: usize, familiar_pct: usize) -> usize {
    (wanted * familiar_pct + 50) / 100
}
