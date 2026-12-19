//! Empirical, per-request scaling of compatible, trusted distances.
//! These bands rank evidence; they are not probabilities of listener approval.
use std::collections::{HashMap, HashSet};

use super::{radio::Neighborhood, tags, Candidate};
use crate::recommendations::models::SeedKind;

const MIN_CONTROLS: usize = 12;
const MIN_SPREAD: f64 = 0.15;
const MIN_REJECT_MARGIN: f64 = 0.03;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Evidence {
    Missing,
    Rejected,
    Weak(f64),
    Supported(f64),
}

pub(super) struct ReferenceScale {
    scores: Vec<f64>,
    band: Option<(f64, f64)>,
    positive_peak: Option<f64>,
    bootstrap_low: f64,
}

impl ReferenceScale {
    pub(super) fn from_scores(mut scores: Vec<f64>) -> Self {
        scores.retain(|s| s.is_finite() && (-1.0..=1.0).contains(s));
        scores.sort_by(f64::total_cmp);
        let band = (scores.len() >= MIN_CONTROLS)
            .then(|| {
                let n = scores.len() - 1;
                (scores[n / 4], scores[n * 3 / 4])
            })
            .filter(|(low, high)| high - low >= MIN_SPREAD);
        let positive_peak = scores.last().copied().filter(|v| *v > 0.0);
        let bootstrap_low = scores.first().copied().unwrap_or(0.0).max(0.0);
        Self {
            scores,
            band,
            positive_peak,
            bootstrap_low,
        }
    }

    pub(super) fn classify(&self, score: Option<f64>) -> Evidence {
        let Some(value) = score.filter(|s| s.is_finite() && (-1.0..=1.0).contains(s)) else {
            return Evidence::Missing;
        };
        if let Some((low, high)) = self.band {
            // Use the lower shoulder and require a measurable gap. Dense,
            // near-uniform samples must not invent a reject boundary.
            if value < low - ((high - low) * 0.20).max(MIN_REJECT_MARGIN) {
                return Evidence::Rejected;
            }
            let strength = if value > high {
                let start = self.scores.partition_point(|score| *score <= high);
                0.75 + 0.25 * percentile(&self.scores[start..], value)
            } else {
                0.75 * ((value - low) / (high - low)).clamp(0.0, 1.0)
            };
            if strength >= 0.5 && value > 0.0 {
                Evidence::Supported(strength)
            } else {
                Evidence::Weak(strength)
            }
        } else if value < -0.10 && self.positive_peak.is_some_and(|best| best - value >= 0.65) {
            // Explicit anti-alignment plus a positive reference is stronger
            // evidence than a missing vector; this is not a genre threshold.
            Evidence::Rejected
        } else if value > 0.0 {
            let ordinal = percentile(&self.scores, value);
            let contrasted = self.positive_peak.is_some_and(|peak| {
                peak - self.bootstrap_low >= MIN_SPREAD
                    && value >= self.bootstrap_low + 0.65 * (peak - self.bootstrap_low)
            });
            // Without a fitted control, permit only a conspicuous positive
            // cluster or a geometrically close direction (within 30 degrees).
            if contrasted || value >= 3.0_f64.sqrt() / 2.0 {
                Evidence::Supported(ordinal)
            } else {
                Evidence::Weak(ordinal)
            }
        } else {
            Evidence::Weak(0.0)
        }
    }
}

fn percentile(scores: &[f64], value: f64) -> f64 {
    let below = scores.partition_point(|x| *x < value);
    let above = scores.partition_point(|x| *x <= value);
    (below + above) as f64 / (2 * scores.len().max(1)) as f64
}

/// One control per canonical work and compatible space, without the exact
/// radio seed. Select deterministically; input order is not itself evidence.
pub(crate) struct Calibration<'a> {
    by_space: HashMap<(&'a str, &'a str), ReferenceScale>,
}

impl<'a> Calibration<'a> {
    pub(crate) fn measure(candidates: &'a [Candidate], seed: Option<&str>) -> Self {
        let mut ordered: Vec<_> = candidates.iter().collect();
        ordered.sort_by(|a, b| a.id.cmp(&b.id));
        let mut work = HashSet::new();
        let mut grouped = HashMap::<_, Vec<_>>::new();
        for candidate in ordered {
            let Some((model, version)) = candidate.embedding_version.as_ref() else {
                continue;
            };
            let Some(value) = candidate.embedding_cosine.filter(|s| s.is_finite()) else {
                continue;
            };
            if seed == Some(candidate.id.as_str()) {
                continue;
            }
            let space = (model.as_str(), version.as_str());
            if work.insert((space, &candidate.work_id)) {
                grouped.entry(space).or_default().push(value);
            }
        }
        Self {
            by_space: grouped
                .into_iter()
                .map(|(k, v)| (k, ReferenceScale::from_scores(v)))
                .collect(),
        }
    }

    pub(super) fn for_station(candidates: &'a [Candidate], seed: &Neighborhood) -> Self {
        let mut calibration = Self::measure(candidates, Some(&seed.seed_id));
        for (space, scale) in &mut calibration.by_space {
            let controls = seed
                .control_scores
                .as_ref()
                .filter(|x| x.model == space.0 && x.version == space.1 && !x.scores.is_empty());
            let controls = controls.map(|x| ReferenceScale::from_scores(x.scores.clone()));
            if let Some(controls) = &controls {
                scale.bootstrap_low = scale.bootstrap_low.min(controls.bootstrap_low);
                scale.positive_peak = scale
                    .positive_peak
                    .into_iter()
                    .chain(controls.positive_peak)
                    .reduce(f64::max);
            }
            // Sparse or insufficiently spread controls allow local relative
            // ordering only. They cannot supply a fitted rejection floor.
            scale.band = controls.and_then(|x| x.band);
        }
        calibration
    }

    fn evidence(&self, candidate: &Candidate) -> Evidence {
        let (Some((model, version)), Some(value)) =
            (&candidate.embedding_version, candidate.embedding_cosine)
        else {
            return Evidence::Missing;
        };
        let space = (model.as_str(), version.as_str());
        self.by_space.get(&space).map_or_else(
            || ReferenceScale::from_scores(Vec::new()).classify(Some(value)),
            |scale| scale.classify(Some(value)),
        )
    }

    pub(super) fn has_samples(&self) -> bool {
        !self.by_space.is_empty()
    }

    pub(crate) fn cluster_support(&self, candidate: &Candidate) -> Option<f64> {
        match self.evidence(candidate) {
            Evidence::Supported(value) => Some(0.55 + 0.45 * value),
            _ => None,
        }
    }

    pub(super) fn signal(&self, candidate: &Candidate) -> Option<f64> {
        match self.evidence(candidate) {
            Evidence::Missing => None,
            Evidence::Rejected => Some(0.0),
            Evidence::Weak(value) => Some(0.45 * value),
            Evidence::Supported(value) => Some(0.55 + 0.45 * value),
        }
    }

    pub(crate) fn supported(&self, candidate: &Candidate) -> bool {
        matches!(self.evidence(candidate), Evidence::Supported(_))
    }

    pub(super) fn radio_relevance(
        &self,
        seed: &Neighborhood,
        candidate: &Candidate,
    ) -> Option<f64> {
        if matches!(seed.kind, SeedKind::Recording) && seed.seed_id == candidate.id {
            return Some(1.0);
        }
        let direct = seed.external_tracks.contains(&candidate.id);
        let recording_overlap = seed
            .recording_tags
            .intersection(&candidate.recording_tags)
            .count();
        let tags = tags::similarity(&seed.tags, &candidate.tags);
        let same_artist = seed.same_artist(candidate);
        let relation = seed.has_relation(candidate);
        let disagree = !seed.recording_tags.is_empty()
            && !candidate.recording_tags.is_empty()
            && recording_overlap == 0;
        let evidence = self.evidence(candidate);
        if let Evidence::Supported(strength) = evidence {
            return Some(match seed.kind {
                SeedKind::Recording => 0.78 + 0.22 * strength,
                SeedKind::Artist => 0.73 + 0.23 * strength + if same_artist { 0.04 } else { 0.0 },
            });
        }
        if evidence == Evidence::Rejected {
            return None;
        }
        let weak = matches!(evidence, Evidence::Weak(_));
        match seed.kind {
            SeedKind::Recording if direct => Some(0.61),
            SeedKind::Recording if recording_overlap > 0 => Some(0.55),
            SeedKind::Recording if disagree || weak => None,
            SeedKind::Recording if same_artist => Some(0.39),
            SeedKind::Recording if relation && tags.is_none_or(|value| value > 0.0) => Some(0.34),
            SeedKind::Recording if tags.is_some_and(|value| value >= 0.30) => Some(0.30),
            SeedKind::Artist if same_artist => Some(0.62),
            SeedKind::Artist if relation => Some(0.49),
            SeedKind::Artist if tags.is_some_and(|value| value >= 0.25) => Some(0.39),
            _ => None,
        }
    }
}
