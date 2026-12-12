//! Feature scoring, pairwise similarity and radio seed boosts.

use super::{days_from_date, embedding_scoring, tags, Boost, Candidate, Pool, DAY_MS};

impl Pool {
    pub(crate) fn release_affinity(&self, artist: Option<&String>) -> Option<f64> {
        let artist = artist?;
        (!self.affinity.is_empty() || !self.followed.is_empty())
            .then(|| self.artist_affinity(Some(artist), Boost::default()))
    }

    pub(crate) fn release_similarity(
        &self,
        artist_tags: &std::collections::HashMap<String, f64>,
    ) -> Option<f64> {
        tags::similarity(&self.tags, artist_tags)
    }

    fn artist_affinity(&self, artist: Option<&String>, boost: Boost) -> f64 {
        let Some(artist) = artist else {
            return boost.affinity_floor;
        };
        let base = self.affinity.get(artist).copied().unwrap_or(0.0);
        // Отслеживаемый исполнитель считается любимым и получает максимальный вес A.
        let base = if self.followed.contains(artist) {
            base.max(1.0)
        } else {
            base
        };
        let boosted = match boost.artist {
            Some(extra) => (base + extra).clamp(0.0, 1.0),
            None => base,
        };
        boosted.max(boost.affinity_floor)
    }

    fn novelty(&self, id: &str, now: i64, boost: Boost) -> f64 {
        let base = match self.last_attempt.get(id) {
            Some(at) => (now - at).div_euclid(DAY_MS) as f64 / 30.0,
            None => 1.0,
        };
        let base = base.clamp(0.0, 1.0);
        match boost.novelty {
            Some(extra) => (base + extra).clamp(0.0, 1.0),
            None => base,
        }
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
    pub(crate) fn score(&self, candidate: &Candidate, now: i64, boost: Boost) -> f64 {
        let artist_weight = if boost.affinity_floor > 0.0 {
            0.36
        } else {
            0.24
        };
        let novelty = self.novelty(&candidate.id, now, boost);
        let mut terms = vec![(0.12, novelty), (0.10, candidate.source_quality)];
        if !self.affinity.is_empty() || !self.followed.is_empty() || boost.affinity_floor > 0.0 {
            let artist = candidate
                .artists
                .iter()
                .map(|artist| self.artist_affinity(Some(artist), boost))
                .reduce(f64::max);
            if let Some(artist) = artist {
                terms.push((artist_weight, artist));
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

    pub(crate) fn seed_similarity(&self, seed: Option<&str>, candidate: &Candidate) -> f64 {
        let Some(seed) = seed else {
            return 0.0;
        };
        if candidate.id == seed {
            return 1.0;
        }
        let seeds: Vec<&str> = if candidate.artists.iter().any(|artist| artist == seed) {
            self.candidates
                .iter()
                .filter(|other| other.artists.iter().any(|artist| artist == seed))
                .map(|other| other.id.as_str())
                .collect()
        } else {
            vec![seed]
        };
        seeds
            .iter()
            .map(|seed| {
                self.candidates
                    .iter()
                    .find(|other| other.id == **seed)
                    .map_or(0.0, |other| Self::similarity(other, candidate))
            })
            .fold(0.0_f64, f64::max)
    }

    // Усиление признаков для радио: семени исполнителя гарантирован максимальный A
    // (кроме кандидатов с негативом семени), семени записи повышает A и свежим
    // записям того же ведущего исполнителя.
    pub(crate) fn seed_boost(&self, seed: Option<(&str, &str)>, now: i64) -> Boost {
        let Some((seed_kind, seed_id)) = seed else {
            return Boost::default();
        };
        let mut boost = Boost::default();
        if seed_kind == "artist" && self.negative.get(seed_id).copied().unwrap_or(0.0) <= 0.0 {
            boost.affinity_floor = 0.60;
        }
        if seed_kind == "recording" {
            boost.artist = Some(0.24);
            let lead = self
                .candidates
                .iter()
                .find(|candidate| candidate.id == seed_id)
                .and_then(|candidate| candidate.lead_artist.clone());
            let attempts = self
                .candidates
                .iter()
                .filter(|candidate| candidate.lead_artist == lead)
                .filter_map(|candidate| self.last_attempt.get(&candidate.id))
                .max();
            boost.novelty = Some(match attempts {
                Some(at) => (30 - (now - at).div_euclid(DAY_MS)).max(0) as f64 / 30.0,
                None => 1.0,
            });
        }
        boost
    }
}
