//! Feature scoring, pairwise similarity and station-specific ranking.

use super::{
    days_from_date, embedding_scoring, relevance::Calibration, tags, Candidate, Pool, DAY_MS,
};
use crate::recommendations::{models::SeedKind, tuning::Policy};

#[derive(Clone, Copy)]
pub(crate) enum PersonalPolicy {
    Mix(Policy),
    Wave,
    Theme(Policy),
}

impl PersonalPolicy {
    fn weights(self) -> [f64; 6] {
        // novelty, source, affinity, tags, freshness, audio. Values are bound
        // to the recommendation config version, not client-provided.
        let (mut weights, policy) = match self {
            Self::Mix(policy) => ([0.12, 0.10, 0.24, 0.24, 0.05, 0.25], policy),
            Self::Theme(policy) => ([0.18, 0.10, 0.14, 0.32, 0.05, 0.21], policy),
            Self::Wave => return [0.22, 0.09, 0.18, 0.18, 0.04, 0.29],
        };
        weights[0] *= f64::from(policy.novelty_percent) / 100.0;
        let preference = f64::from(policy.preference_percent) / 100.0;
        weights[2] *= preference;
        weights[3] *= preference;
        weights
    }
}

impl Pool {
    pub(crate) fn has_taste(&self, calibration: &Calibration<'_>) -> bool {
        self.affinity.values().any(|value| *value > 0.0)
            || !self.followed.is_empty()
            || !self.tags.is_empty()
            || calibration.has_samples()
    }

    pub(crate) fn taste_artist_seeds(&self) -> Vec<&str> {
        let mut candidates: Vec<_> = self
            .followed
            .iter()
            .chain(self.affinity.keys())
            .map(String::as_str)
            .collect();
        candidates.sort_unstable_by(|a, b| {
            self.artist_affinity(b)
                .total_cmp(&self.artist_affinity(a))
                .then(a.cmp(b))
        });
        candidates.dedup();
        candidates.truncate(40);
        candidates
    }

    pub(crate) fn daily_relevance(
        &self,
        item: &Candidate,
        calibration: &Calibration<'_>,
        known_neighbor: bool,
    ) -> bool {
        self.daily_relevance_at(item, calibration, known_neighbor, 8)
    }

    pub(crate) fn daily_relevance_at(
        &self,
        item: &Candidate,
        calibration: &Calibration<'_>,
        known_neighbor: bool,
        threshold_percent: u8,
    ) -> bool {
        if self
            .negative
            .get(&item.id)
            .is_some_and(|value| *value >= 1.0)
        {
            return false;
        }
        item.familiar
            || known_neighbor
            || !self.has_taste(calibration)
            || item
                .artists
                .iter()
                .any(|artist| self.artist_affinity(artist) > 0.0)
            || tags::similarity(&self.tags, &item.tags)
                .is_some_and(|value| value >= f64::from(threshold_percent) / 100.0)
            || calibration.cluster_support(item).is_some()
    }

    pub(crate) fn daily_score(
        &self,
        item: &Candidate,
        now: i64,
        calibration: &Calibration<'_>,
        policy: Policy,
    ) -> f64 {
        self.personal_score(item, now, PersonalPolicy::Mix(policy), calibration)
            + self.daily_bonus(item)
    }

    fn daily_bonus(&self, item: &Candidate) -> f64 {
        if item.familiar {
            if item.liked {
                0.035
            } else {
                0.0
            }
        } else if !item.downloaded {
            0.025
        } else {
            0.0
        }
    }

    pub(crate) fn release_affinity(&self, artist: Option<&String>) -> Option<f64> {
        let artist = artist?;
        (!self.affinity.is_empty() || !self.followed.is_empty())
            .then(|| self.artist_affinity(artist))
    }

    pub(crate) fn release_similarity(
        &self,
        artist_tags: &std::collections::HashMap<String, f64>,
    ) -> Option<f64> {
        tags::similarity(&self.tags, artist_tags)
    }

    fn artist_affinity(&self, artist: &str) -> f64 {
        let base = self.affinity.get(artist).copied().unwrap_or(0.0);
        // Отслеживаемый исполнитель считается любимым и получает максимальный вес A.
        if self.followed.contains(artist) {
            base.max(1.0)
        } else {
            base
        }
    }

    pub(in crate::recommendations) fn acoustic_penalty(&self, candidate: &Candidate) -> f64 {
        self.penalty(candidate)
    }

    pub(in crate::recommendations) fn acoustic_novelty(
        &self,
        candidate: &Candidate,
        now: i64,
    ) -> f64 {
        self.novelty(&candidate.id, now)
    }

    fn novelty(&self, id: &str, now: i64) -> f64 {
        let base = match self.last_attempt.get(id) {
            Some(at) => (now - at).div_euclid(DAY_MS) as f64 / 30.0,
            None => 1.0,
        };
        base.clamp(0.0, 1.0)
    }

    // D — штраф пропусков: максимум негативных весов профиля по записям и исполнителям.
    fn penalty(&self, candidate: &Candidate) -> f64 {
        let recording = self.negative.get(&candidate.id).copied().unwrap_or(0.0);
        let artist = candidate
            .artists
            .iter()
            .filter_map(|artist| self.negative.get(artist))
            .fold(0.0_f64, |acc, value| acc.max(*value));
        let tags = tags::similarity(&self.negative_tags, &candidate.tags).unwrap_or_default() * 0.5;
        recording.max(artist).max(tags).clamp(0.0, 1.0)
    }

    fn freshness(&self, candidate: &Candidate, now: i64) -> Option<f64> {
        let epoch = candidate.first_date.as_deref().and_then(days_from_date)?;
        let today = now.div_euclid(DAY_MS);
        (epoch <= today).then(|| (1.0 - (today - epoch) as f64 / 90.0).max(0.0))
    }

    pub(crate) fn personal_score(
        &self,
        candidate: &Candidate,
        now: i64,
        policy: PersonalPolicy,
        calibration: &Calibration<'_>,
    ) -> f64 {
        self.personal_terms(candidate, now, policy, calibration.signal(candidate))
    }

    #[cfg(test)]
    pub(super) fn score(&self, candidate: &Candidate, now: i64) -> f64 {
        if let Some(neighborhood) = &self.radio {
            return self.baseline_radio_score(candidate, now, neighborhood);
        }
        let embedding = candidate
            .embedding_cosine
            .map(|cosine| (1.0 + cosine) / 2.0);
        self.personal_terms(
            candidate,
            now,
            PersonalPolicy::Mix(crate::recommendations::tuning::Tuning::default().daily),
            embedding,
        )
    }

    fn personal_terms(
        &self,
        candidate: &Candidate,
        now: i64,
        policy: PersonalPolicy,
        embedding: Option<f64>,
    ) -> f64 {
        let terms = self.evidence_terms(candidate, now, embedding);
        let (score, weights) = policy
            .weights()
            .into_iter()
            .zip(terms)
            .filter_map(|(weight, value)| value.map(|value| (weight * value, weight)))
            .fold((0.0, 0.0), |(s, w), (x, d)| (s + x, w + d));
        (score / weights - 0.35 * self.penalty(candidate)).clamp(0.0, 1.0)
    }

    fn evidence_terms(
        &self,
        candidate: &Candidate,
        now: i64,
        embedding: Option<f64>,
    ) -> [Option<f64>; 6] {
        let affinity = (!self.affinity.is_empty() || !self.followed.is_empty())
            .then(|| {
                candidate
                    .artists
                    .iter()
                    .map(|id| self.artist_affinity(id))
                    .reduce(f64::max)
            })
            .flatten();
        [
            Some(self.novelty(&candidate.id, now)),
            Some(candidate.source_quality),
            affinity,
            tags::similarity(&self.tags, &candidate.tags),
            self.freshness(candidate, now),
            embedding,
        ]
    }

    pub(crate) fn explain_daily(
        &self,
        candidate: &Candidate,
        now: i64,
        calibration: &Calibration<'_>,
        policy: Policy,
    ) -> serde_json::Value {
        let terms = self.evidence_terms(candidate, now, calibration.signal(candidate));
        let weights = PersonalPolicy::Mix(policy).weights();
        let total: f64 = weights
            .into_iter()
            .zip(terms)
            .filter_map(|(w, t)| t.map(|_| w))
            .sum();
        let contributions: Vec<_> = weights
            .into_iter()
            .zip(terms)
            .map(|(w, term)| term.map(|term| w * term / total))
            .collect();
        serde_json::json!({
            "novelty":contributions[0],"source_quality":contributions[1],
            "affinity":contributions[2],"tags":contributions[3],"freshness":contributions[4],
            "audio":contributions[5],"negative_feedback":-0.35*self.penalty(candidate),
            "known_or_new_bonus":self.daily_bonus(candidate),"identity_confidence":null
        })
    }

    pub(crate) fn station_calibration<'a>(
        &'a self,
        candidates: &'a [Candidate],
    ) -> Calibration<'a> {
        self.radio.as_ref().map_or_else(
            || Calibration::measure(candidates, None),
            |seed| Calibration::for_station(candidates, seed),
        )
    }

    pub(crate) fn explain_radio_fallback(&self, candidate: &mut Candidate) {
        candidate.embedding_cosine = None;
        candidate.embedding_vector = None;
        candidate.embedding_version = None;
        candidate.scoring_source = if self
            .radio
            .as_ref()
            .and_then(|seed| tags::similarity(&seed.tags, &candidate.tags))
            .is_some_and(|score| score > 0.0)
        {
            super::ScoringSource::Tags
        } else {
            super::ScoringSource::Metadata
        };
    }

    pub(crate) fn radio_relevance(
        &self,
        candidate: &Candidate,
        calibration: &Calibration<'_>,
    ) -> Option<f64> {
        calibration.radio_relevance(self.radio.as_ref()?, candidate)
    }

    pub(crate) fn station_score(&self, candidate: &Candidate, now: i64, relevance: f64) -> f64 {
        let affinity = candidate
            .artists
            .iter()
            .map(|id| self.artist_affinity(id))
            .fold(0.0, f64::max);
        let recording = self
            .radio
            .as_ref()
            .is_some_and(|seed| matches!(seed.kind, SeedKind::Recording));
        let (relevance_weight, affinity_weight, novelty_weight, source_weight) = if recording {
            (0.86, 0.03, 0.07, 0.04)
        } else {
            (0.77, 0.08, 0.09, 0.06)
        };
        (relevance_weight * relevance
            + affinity_weight * affinity
            + novelty_weight * self.novelty(&candidate.id, now)
            + source_weight * candidate.source_quality
            - 0.35 * self.penalty(candidate))
        .clamp(0.0, 1.0)
    }

    // Сходство: при наличии эмбеддингов с допущенной моделью и той же версии
    // используем cosine similarity (версии скорятся раздельно: не смешиваем
    // результаты разных версий). При отсутствии — теговй скор (фолбэк на теги).
    // Сходство для diversity correction: score' = score - .18*max(sim_to_selected).
    pub(crate) fn similarity(a: &Candidate, b: &Candidate) -> f64 {
        // Если оба кандидата имеют эмбеддинги с той же версией — используем cosine.
        // Версии совпадают — используем cosine similarity из реальных векторов.
        if let (Some(a_ver), Some(b_ver)) =
            (a.embedding_version.as_ref(), b.embedding_version.as_ref())
        {
            if a_ver.0 == b_ver.0 && a_ver.1 == b_ver.1 {
                // Для L2-нормализованных векторов cosine = dot product between vectors.
                // Сходство = cosine (0.0...1.0).
                if let Some(value) = Self::compute_pairwise_cosine(a, b) {
                    return value.max(0.0);
                }
            }
        }
        // Фолбэк на теги при отсутствии эмбеддингов или разных версий.
        if let Some(similarity) = tags::similarity(&a.tags, &b.tags) {
            similarity
        } else if a.lead_artist.is_some() && a.lead_artist == b.lead_artist {
            1.0
        } else if a.release_id.is_some() && a.release_id == b.release_id {
            0.5
        } else if a.artists.iter().any(|artist| b.artists.contains(artist)) {
            0.3
        } else {
            0.0
        }
    }

    // Вычисляет cosine similarity между двумя кандидатами с той же моделью/версией.
    // Векторы читаются в bounded blocks (порциями), память не растёт линейно.
    // Для L2-нормализованных векторов cosine = dot product.
    fn compute_pairwise_cosine(a: &Candidate, b: &Candidate) -> Option<f64> {
        embedding_scoring::cosine(
            a.embedding_vector.as_deref()?,
            b.embedding_vector.as_deref()?,
        )
    }

    pub(crate) fn is_seed_artist(&self, candidate: &Candidate) -> bool {
        self.radio
            .as_ref()
            .is_some_and(|radio| radio.same_artist(candidate))
    }

    #[cfg(test)]
    fn baseline_radio_score(
        &self,
        candidate: &Candidate,
        now: i64,
        seed: &super::radio::Neighborhood,
    ) -> f64 {
        let tags = tags::similarity(&seed.tags, &candidate.tags);
        let affinity = candidate
            .artists
            .iter()
            .filter_map(|artist| self.release_affinity(Some(artist)))
            .reduce(f64::max);
        let novelty = Some(self.novelty(&candidate.id, now));
        let source = Some(candidate.source_quality);
        let related = seed.has_relation(candidate).then_some(0.8);
        let embedding = candidate
            .embedding_cosine
            .map(|cosine| (1.0 + cosine) / 2.0);
        let terms = match seed.kind {
            SeedKind::Artist => {
                let relation = if seed.same_artist(candidate) {
                    Some(1.0)
                } else {
                    related.or(tags).or(embedding)
                };
                [
                    (0.40, relation),
                    (0.24, affinity),
                    (0.16, tags),
                    (0.12, novelty),
                    (0.08, source),
                ]
            }
            SeedKind::Recording => {
                let similarity = embedding
                    .or(tags)
                    .or(related)
                    .or_else(|| seed.same_artist(candidate).then_some(0.25));
                [
                    (0.42, similarity),
                    (0.20, tags),
                    (0.20, affinity),
                    (0.10, novelty),
                    (0.08, source),
                ]
            }
        };
        let (score, weights) =
            terms
                .into_iter()
                .fold((0.0, 0.0), |(sum, weights), (weight, value)| {
                    value.map_or((sum, weights), |value| {
                        (sum + value * weight, weights + weight)
                    })
                });
        (score / weights - 0.35 * self.penalty(candidate)).clamp(0.0, 1.0)
    }
}
