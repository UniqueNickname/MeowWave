// Сборка кандидатов, признаки и ранжирование рекомендательного конвейера.
// Используются профиль вкуса, каталог, лайки, попытки прослушивания,
// сохранённые альбомы и доступность устройств. Эмбеддинги (E) в
// формуле [RECOMMENDATIONS.md] допускаются при допущенной модели; при отсутствии
// совместимого вектора или допущенной модели — теговй скор сохраняется без
// изменений (фолбэк на теги, OQ-03). Результаты разных версий моделей не
// смешиваются (версии скорятся раздельно, docs/EMBEDDINGS.md). Блочная cosine
// близость: векторы читаются порциями, память не растёт линейно с таблицей.

//! Module map: candidate collection, feature scoring, ranking/diversity,
//! thematic templates, date conversion and history queries are separate.
//! Keep the existing pipeline API here; open the relevant submodule for edits.

use crate::auth::AuthFailure;
use sqlx::SqliteConnection;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

mod candidates;
mod dates;
mod discovery;
mod embedding_scoring;
mod history;
mod radio;
mod ranking;
mod relevance;
mod scoring;
mod tags;
mod templates;
mod thematic_candidates;

#[cfg(test)]
mod tests;

pub(super) use candidates::{build_acoustic_pool, load_specialized_candidates};
pub(crate) use candidates::{build_pool, build_radio_pool, build_thematic_pool};
pub(crate) use dates::{date_string, days_from_date, decade_of};
pub(super) use embedding_scoring::{acoustic_references, acoustic_references_excluding};
pub(crate) use history::{recent_issuances, recent_run_ids, recently_heard};
pub(crate) use ranking::{diversify_after, diversify_more, seed_hash, soft_candidates, Limits};
pub(crate) use relevance::Calibration;
pub(crate) use scoring::PersonalPolicy;
#[cfg(test)]
use templates::matches;
pub(crate) use templates::{assess, template_match, templates, ThemeMatch};

pub(crate) const CONFIG_VERSION: &str = "recommendations-v5";
use crate::sync::TASTE_CONFIG_VERSION;
pub(crate) const DAY_MS: i64 = 86_400_000;
pub(crate) const DAILY_MINIMUM: usize = 12;
pub(crate) const WEEKLY_TARGET: usize = 10;
pub(crate) const TEMPLATE_LIMIT: usize = 6;

const EMBEDDING_BLOCK: usize = 250; // ≤250 для подсчёта cosine [RECOMMENDATIONS.md]

// Источник скоринга: теги (фолбэк при отсутствии вектора) или эмбеддинг
// (косинусная близость при допущенной модели и совместимом векторе).
// Версии скорятся раздельно — результаты разных версий не смешиваются.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ScoringSource {
    #[default]
    Metadata,
    Tags,
    Embedding {
        model_id: String,
        version: String,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) id: String,
    pub(crate) work_id: String,
    pub(crate) artists: Vec<String>,
    pub(crate) lead_artist: Option<String>,
    pub(crate) release_id: Option<String>,
    pub(crate) release_group_id: Option<String>,
    pub(crate) first_date: Option<String>,
    pub(crate) familiar: bool,
    pub(crate) liked: bool,
    pub(crate) downloaded: bool,
    source_quality: f64,
    tags: HashMap<String, f64>,
    recording_tags: HashSet<String>,
    pub(crate) embedding_cosine: Option<f64>,
    pub(crate) embedding_version: Option<(String, String)>,
    pub(crate) scoring_source: ScoringSource,
    // Вектор (float32 LE, dim элементов) для pairwise cosine в diversity
    // correction. Хранится для ≤1000 кандидатов — память bounded, не растёт
    // линейно с таблицей эмбеддингов. Версии скорятся раздельно: не смешиваем.
    pub(crate) embedding_vector: Option<Vec<f32>>,
}

impl Candidate {
    pub(in crate::recommendations) fn has_observed_audio(&self) -> bool {
        self.downloaded || self.source_quality >= 0.9
    }
}

pub(crate) struct Pool {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) profile_version: Option<i64>,
    followed: HashSet<String>,
    affinity: HashMap<String, f64>,
    negative: HashMap<String, f64>,
    last_attempt: HashMap<String, i64>,
    tags: HashMap<String, f64>,
    negative_tags: HashMap<String, f64>,
    radio: Option<radio::Neighborhood>,
}

pub(crate) struct Template {
    pub(crate) id: String,
    pub(crate) version: String,
    pub(crate) title_key: String,
    pub(crate) predicate: Predicate,
    pub(crate) size: usize,
    pub(crate) min_candidates: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Predicate {
    pub(crate) decade: Option<i64>,
    pub(crate) min_year: Option<i64>,
    pub(crate) max_year: Option<i64>,
    pub(crate) tags_any: Vec<String>,
    pub(crate) recording_tags_any: Vec<String>,
    pub(crate) excluded_tags: Vec<String>,
    pub(crate) preferred_tags: Vec<String>,
    pub(crate) measurement: Option<templates::Measurement>,
}

pub(crate) fn score_cmp(left: &f64, right: &f64) -> Ordering {
    right.total_cmp(left)
}

#[cfg(test)]
mod relevance_tests;

pub(in crate::recommendations) async fn load_wave_references(
    db: &mut SqliteConnection,
    owner: &str,
    now: i64,
    ids: &[String],
) -> Result<Vec<Candidate>, AuthFailure> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = load_specialized_candidates(db, owner, ids).await?;
    let profiles = embedding_scoring::taste_profiles(db, owner, now).await?;
    embedding_scoring::apply(db, &mut items, &profiles).await?;
    tags::apply(db, &mut items).await?;
    Ok(items)
}
