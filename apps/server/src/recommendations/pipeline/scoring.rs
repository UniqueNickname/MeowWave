//! Feature scoring, pairwise similarity and station-specific ranking.

use super::{days_from_date, embedding_scoring, tags, Candidate, Pool, DAY_MS};
use crate::recommendations::models::SeedKind;

impl Pool {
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

    // Missing positive signals do not contribute to the denominator.
    pub(crate) fn score(&self, candidate: &Candidate, now: i64) -> f64 {
        if let Some(neighborhood) = &self.radio {
            return self.radio_score(candidate, now, neighborhood);
        }
        let novelty = self.novelty(&candidate.id, now);
        let mut terms = vec![(0.12, novelty), (0.10, candidate.source_quality)];
        if !self.affinity.is_empty() || !self.followed.is_empty() {
            let artist = candidate
                .artists
                .iter()
                .map(|artist| self.artist_affinity(artist))
                .reduce(f64::max);
            if let Some(artist) = artist {
                terms.push((0.24, artist));
            }
        }
        if let Some(similarity) = tags::similarity(&self.tags, &candidate.tags) {
            terms.push((0.24, similarity));
        }
        if let Some(fresh) = self.freshness(candidate, now) {
            terms.push((0.05, fresh));
        }
        // Добавляем E term при наличии эмбеддинга (допущенная модель).
        if let Some(cosine) = candidate.embedding_cosine {
            terms.push((0.25, (1.0 + cosine) / 2.0));
        }
        let total: f64 = terms.iter().map(|(weight, _)| *weight).sum();
        let positive: f64 = terms.iter().map(|(weight, value)| weight * value).sum();
        (positive / total - 0.35 * self.penalty(candidate)).clamp(0.0, 1.0)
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

    fn radio_score(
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
