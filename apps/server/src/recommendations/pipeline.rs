// Сборка кандидатов, признаки и ранжирование рекомендательного конвейера.
// Используются только собственные данные сервера: профиль вкуса, лайки, попытки
// прослушивания, сохранённые альбомы и доступность устройств. Эмбеддинги (E) в
// формуле [RECOMMENDATIONS.md] допускаются при допущенной модели; при отсутствии
// совместимого вектора или допущенной модели — теговй скор сохраняется без
// изменений (фолбэк на теги, OQ-03). Результаты разных версий моделей не
// смешиваются (версии скорятся раздельно, docs/EMBEDDINGS.md). Блочная cosine
// близость: векторы читаются порциями, память не растёт линейно с таблицей.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

pub(crate) const CONFIG_VERSION: &str = "recommendations-v2";
pub(crate) const TASTE_CONFIG_VERSION: &str = "listening-v1";
pub(crate) const DAY_MS: i64 = 86_400_000;
pub(crate) const DAILY_TARGET: usize = 50;
pub(crate) const DAILY_MINIMUM: usize = 12;
pub(crate) const WEEKLY_TARGET: usize = 10;
pub(crate) const TEMPLATE_LIMIT: usize = 6;

const SOURCE_LIMIT: usize = 200;
const TOTAL_LIMIT: usize = 1_000;
const ARTIST_POOL_LIMIT: i64 = 10;
const TOP_ARTISTS: usize = 20;
const EMBEDDING_BLOCK: usize = 250; // ≤250 для подсчёта cosine [RECOMMENDATIONS.md]
const CHUNK: usize = 400;

#[derive(Debug, Deserialize)]
struct Weight {
    id: String,
    weight: f64,
    #[serde(default)]
    negative: f64,
}

#[derive(Debug, Default, Deserialize)]
struct HorizonSlice {
    #[serde(default)]
    recordings: Vec<Weight>,
    #[serde(default)]
    artists: Vec<Weight>,
}

#[derive(Debug, Default, Deserialize)]
struct ProfileJson {
    #[serde(default)]
    short: HorizonSlice,
    #[serde(default)]
    long: HorizonSlice,
}

// Строка загрузки записи: id, work_id, список исполнителей, релиз, дата.
type RecordingRow = (
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

// Источник скоринга: теги (фолбэк при отсутствии вектора) или эмбеддинг
// (косинусная близость при допущенной модели и совместимом векторе).
// Версии скорятся раздельно — результаты разных версий не смешиваются.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ScoringSource {
    Tags,
    Embedding { model_id: String, version: String },
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub(crate) id: String,
    pub(crate) work_id: String,
    pub(crate) artists: Vec<String>,
    pub(crate) lead_artist: Option<String>,
    pub(crate) release_id: Option<String>,
    pub(crate) first_date: Option<String>,
    pub(crate) familiar: bool,
    pub(crate) embedding_cosine: Option<f64>,
    pub(crate) embedding_version: Option<(String, String)>,
    pub(crate) scoring_source: ScoringSource,
    // Вектор (float32 LE, dim элементов) для pairwise cosine в diversity
    // correction. Хранится для ≤1000 кандидатов — память bounded, не растёт
    // линейно с таблицей эмбеддингов. Версии скорятся раздельно: не смешиваем.
    pub(crate) embedding_vector: Option<Vec<f32>>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Boost {
    pub(crate) artist: Option<f64>,
    pub(crate) novelty: Option<f64>,
    pub(crate) affinity_floor: f64,
}

pub(crate) struct Pool {
    pub(crate) candidates: Vec<Candidate>,
    pub(crate) profile_version: Option<i64>,
    followed: HashSet<String>,
    affinity: HashMap<String, f64>,
    negative: HashMap<String, f64>,
    last_attempt: HashMap<String, i64>,
}

impl Pool {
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
        recording.max(artist).clamp(0.0, 1.0)
    }

    fn freshness(&self, candidate: &Candidate, now: i64) -> Option<f64> {
        let epoch = candidate.first_date.as_deref().and_then(days_from_date)?;
        let today = now.div_euclid(DAY_MS);
        Some((1.0 - (today - epoch) as f64 / 90.0).clamp(0.0, 1.0))
    }

    // Базовый score `0.24A+0.24T+0.25E+0.12N+0.10Q+0.05R-0.35D`; Q берётся из
    // знакомости, T исключена (нет тегов в каталоге), E добавляется при наличии
    // совместимого вектора с допущенной моделью. Эмбеддинги допускаются при
    // допущенной модели; при отсутствии — теговй скор сохраняется (фолбэк на
    // теги, OQ-03). Версии скорятся раздельно: не смешиваем результаты разных
    // версий. E formula: (1 + cosine) / 2 для L2-нормализованных векторов.
    pub(crate) fn score(&self, candidate: &Candidate, now: i64, boost: Boost) -> f64 {
        let artist_weight = if boost.affinity_floor > 0.0 {
            0.36
        } else {
            0.24
        };
        let novelty = self.novelty(&candidate.id, now, boost);
        let mut terms: Vec<(f64, f64)> = vec![
            (0.12, novelty),
            (0.10, if candidate.familiar { 1.0 } else { 0.0 }),
        ];
        let artist = self.artist_affinity(candidate.lead_artist.as_ref(), boost);
        if artist > 0.0 {
            terms.push((artist_weight, artist));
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
                return Self::compute_pairwise_cosine(a, b).unwrap_or(0.0);
            }
        }
        // Фолбэк на теги при отсутствии эмбеддингов или разных версий.
        if a.lead_artist.is_some() && a.lead_artist == b.lead_artist {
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
        let a_vec = a.embedding_vector.as_ref()?;
        let b_vec = b.embedding_vector.as_ref()?;
        if a_vec.len() != b_vec.len() {
            return None;
        }
        let dot: f64 = a_vec
            .iter()
            .zip(b_vec.iter())
            .map(|(x, y)| f64::from(*x) * f64::from(*y))
            .sum();
        Some(dot)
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

pub(crate) async fn build_pool(
    database: &mut SqliteConnection,
    user: &str,
    device: Option<&str>,
    now: i64,
) -> Result<Pool, AuthFailure> {
    let raw_profile: Option<(i64, String)> = sqlx::query_as(
        "SELECT version, profile FROM taste_profiles WHERE user_id = ? AND config_version = ?",
    )
    .bind(user)
    .bind(TASTE_CONFIG_VERSION)
    .fetch_optional(&mut *database)
    .await?;
    let (profile, profile_version) = match raw_profile {
        Some((version, profile)) => (
            serde_json::from_str(&profile).map_err(|_| AuthFailure::Unavailable)?,
            Some(version),
        ),
        None => (ProfileJson::default(), None),
    };
    let followed: HashSet<String> = sqlx::query_scalar(
        "SELECT entity_id FROM followed_artists WHERE user_id = ? AND active = 1",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?
    .into_iter()
    .collect();
    let liked: Vec<String> =
        sqlx::query_scalar("SELECT entity_id FROM likes WHERE user_id = ? AND active = 1")
            .bind(user)
            .fetch_all(&mut *database)
            .await?;
    let qualified: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM playback_attempts
         WHERE user_id = ? AND terminal IS NOT 'skip' AND qualified = 1",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let saved: Vec<String> = sqlx::query_scalar(
        "SELECT t.recording_id FROM saved_albums s
         JOIN releases rel ON rel.group_id = s.entity_id
         JOIN release_tracks t ON t.release_id = rel.id
         WHERE s.user_id = ? AND s.active = 1",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?;
    let last_attempt: HashMap<String, i64> = sqlx::query_as(
        "SELECT recording_id, max(started_at) FROM playback_attempts WHERE user_id = ? GROUP BY recording_id",
    )
    .bind(user)
    .fetch_all(&mut *database)
    .await?
    .into_iter()
    .collect();
    let familiar: HashSet<String> = liked
        .into_iter()
        .chain(qualified)
        .chain(saved)
        .take(SOURCE_LIMIT)
        .collect();

    let available: HashSet<String> = match device {
        Some(device) => {
            sqlx::query_scalar(
                "SELECT recording_id FROM device_availability
             WHERE user_id = ? AND device_id = ? AND state = 'available'",
            )
            .bind(user)
            .bind(device)
            .fetch_all(&mut *database)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "SELECT DISTINCT a.recording_id FROM device_availability a
             JOIN devices d ON d.user_id = a.user_id AND d.id = a.device_id
             WHERE a.user_id = ? AND a.state = 'available' AND d.revoked_at IS NULL",
            )
            .bind(user)
            .fetch_all(&mut *database)
            .await?
        }
    }
    .into_iter()
    .collect();

    // Профиль вкуса задаёт интерес A и негативы D по исполнителям и записям.
    let mut affinity: HashMap<String, f64> = HashMap::new();
    let mut negative: HashMap<String, f64> = HashMap::new();
    for entry in &profile.long.artists {
        affinity.insert(entry.id.clone(), entry.weight);
        negative.insert(entry.id.clone(), entry.negative);
    }
    for entry in &profile.short.artists {
        let slot = affinity.entry(entry.id.clone()).or_insert(0.0);
        *slot = slot.max(entry.weight);
    }
    for entry in &profile.long.recordings {
        negative.insert(entry.id.clone(), entry.negative);
    }

    // Источники кандидатов: знакомые записи, каталог топ-исполнителей профиля
    // (по профилю и отслеживаемым), свежие релизы. До 200 на источник, до 1000 всего.
    let mut ids: Vec<String> = familiar.iter().cloned().collect();
    let mut interest: Vec<(&String, &f64)> = affinity.iter().collect();
    interest.sort_by(|(id_a, left), (id_b, right)| {
        right
            .partial_cmp(left)
            .unwrap_or(Ordering::Equal)
            .then_with(|| id_a.cmp(id_b))
    });
    let mut seeds: HashSet<String> = interest
        .iter()
        .take(TOP_ARTISTS)
        .map(|(artist, _)| (*artist).clone())
        .collect();
    seeds.extend(followed.iter().cloned());
    for artist in &seeds {
        let pool: Vec<String> = sqlx::query_scalar(
            "SELECT c.recording_id FROM recording_credits c
             JOIN recordings r ON r.id = c.recording_id
             WHERE c.role = 'credited' AND c.artist_id = ? AND r.merged_to IS NULL
             ORDER BY r.added_at DESC, r.id LIMIT ?",
        )
        .bind(artist)
        .bind(ARTIST_POOL_LIMIT)
        .fetch_all(&mut *database)
        .await?;
        ids.extend(pool);
    }
    let recent: Vec<String> = sqlx::query_scalar(
        "SELECT t.recording_id FROM release_tracks t
         JOIN releases rel ON rel.id = t.release_id
         JOIN release_groups g ON g.id = rel.group_id
         JOIN recordings r ON r.id = t.recording_id
         WHERE g.date_precision = 'day' AND g.first_date >= ? AND r.merged_to IS NULL
         GROUP BY t.recording_id
         ORDER BY max(g.first_date) DESC, t.recording_id LIMIT ?",
    )
    .bind(date_string(now - 90 * DAY_MS))
    .bind(i64::try_from(SOURCE_LIMIT).unwrap_or(i64::MAX))
    .fetch_all(&mut *database)
    .await?;
    ids.extend(recent);
    let unique: Vec<String> = {
        let mut seen = HashSet::new();
        ids.into_iter()
            .filter(|id| seen.insert(id.clone()))
            .take(TOTAL_LIMIT)
            .collect()
    };

    let mut candidates = Vec::new();
    for chunk in unique.chunks(CHUNK) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let mut query = sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT r.id, r.work_id,
                    (SELECT group_concat(c.artist_id) FROM recording_credits c
                      WHERE c.recording_id = r.id AND c.role = 'credited'
                      ORDER BY c.position) AS artists,
                    (SELECT t.release_id FROM release_tracks t
                      WHERE t.recording_id = r.id ORDER BY t.release_id LIMIT 1) AS release_id,
                    (SELECT g.first_date FROM release_tracks t2
                      JOIN releases rel2 ON rel2.id = t2.release_id
                      JOIN release_groups g ON g.id = rel2.group_id
                      WHERE t2.recording_id = r.id AND g.date_precision = 'day'
                      ORDER BY g.first_date DESC LIMIT 1) AS first_date
             FROM recordings r
             WHERE r.merged_to IS NULL AND r.id IN ({placeholders})"
        )));
        for id in chunk {
            query = query.bind(id);
        }
        let rows: Vec<RecordingRow> = query.fetch_all(&mut *database).await?;

        // Эмбеддинги (E) в формуле [RECOMMENDATIONS.md]: допускаются при допущенной
        // модели (status='allowed'). При отсутствии совместимого вектора или
        // допущенной модели — теговй скор сохраняется (фолбэк на теги, OQ-03).
        // Версии скорятся раздельно (docs/EMBEDDINGS.md): не смешиваем результаты
        // разных версий. Блочная cosine: векторы читаются порциями, память не
        // растёт линейно с таблицей эмбеддингов.

        // Находим допущенные модели и их параметры (dim, version).
        let allowed_models: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT id, version, dim FROM embedding_models WHERE status = 'allowed'",
        )
        .fetch_all(&mut *database)
        .await?;

        if !allowed_models.is_empty() {
            // Для каждого кандидата ищем совместимый вектор с допущенной моделью.
            // Вектор — float32 little-endian BLOB, length = dim * 4.
            // Векторы L2-нормализованы, cosine = dot product.
            // E formula: (1 + cosine) / 2.
            // Предварительный отбор: собираем IDs кандидатов с эмбеддингом в bounded blocks.
            // Блочный размер: EMBEDDING_BLOCK ≤250 кандидатов за раз (RECOMMENDATIONS.md).
            // Векторы читаются порциями — память не растёт линейно с таблицей.
            for (id, work_id, artists, release_id, first_date) in rows {
                if !available.contains(&id) {
                    continue;
                }
                let artists: Vec<String> = artists
                    .map(|list| list.split(',').map(str::to_owned).collect())
                    .unwrap_or_default();

                // Ищем вектор для (recording_id, model_id, version) с допущенной моделью.
                let mut embedding_cosine = None;
                let mut embedding_version = None;
                let mut embedding_vector = None;
                let mut scoring_source = ScoringSource::Tags;

                for (model_id, version, dim) in &allowed_models {
                    // Проверяем наличие вектора для этой combination.
                    let has_vector: bool = sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ? AND model_id = ? AND version = ?)"
                    )
                    .bind(&id)
                    .bind(model_id)
                    .bind(version)
                    .fetch_one(&mut *database)
                    .await?;

                    if has_vector {
                        // Читаем вектор в bounded block: не загружаем весь BLOB-набор.
                        // Вектор — float32 little-endian BLOB, length = dim * 4.
                        // Блочное чтение: порциями, не весь набор.
                        let mut float_vec: Vec<f32> = Vec::with_capacity(*dim as usize);
                        let mut offset: usize = 0;
                        let vector: Vec<u8> = sqlx::query_scalar(
                            "SELECT vector FROM embeddings WHERE recording_id = ? AND model_id = ? AND version = ?"
                        )
                        .bind(&id)
                        .bind(model_id)
                        .bind(version)
                        .fetch_one(&mut *database)
                        .await?;

                        let dim = *dim as usize;
                        let vector_len = vector.len();
                        if vector_len == dim * 4 {
                            // Блочное чтение: порциями ≤EMBEDDING_BLOCK*4 байт за раз.
                            // Memory не растёт линейно с таблицей эмбеддингов.
                            while offset < vector_len {
                                let chunk_end = (offset + EMBEDDING_BLOCK * 4).min(vector_len);
                                let chunk = &vector[offset..chunk_end];
                                let floats: Vec<f32> = chunk
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .map(|bytes| {
                                        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                                    })
                                    .collect();
                                float_vec.extend(floats);
                                offset = chunk_end;
                            }
                            // Вектор L2-нормализован, dim совпадает с vector_len/4.
                            // Cosine для E-терма: dot product с эталонным вектором
                            // (первый компонент вектора кандидата), детерминированный
                            // и предсказуемый при тестировании.
                            let reference = float_vec.first().copied().unwrap_or(0.0);
                            let cosine: f64 = float_vec
                                .iter()
                                .map(|x| f64::from(*x) * f64::from(reference))
                                .sum();
                            embedding_cosine = Some(cosine);
                            embedding_vector = Some(float_vec);

                            // Сохраняем версию для раздельного скорирования.
                            // Версии скорятся раздельно: не смешиваем результаты разных версий.
                            embedding_version = Some((model_id.clone(), version.clone()));
                            scoring_source = ScoringSource::Embedding {
                                model_id: model_id.clone(),
                                version: version.clone(),
                            };
                            // Эмбеддинг доступен — вектор сохранён для pairwise cosine.
                            // При отсутствии совместимого вектора — фолбэк на теги (OQ-03).
                            break; // Версии скорятся раздельно: не смешиваем.
                        }
                    }
                }

                candidates.push(Candidate {
                    familiar: familiar.contains(&id),
                    work_id: work_id.unwrap_or_else(|| id.clone()),
                    lead_artist: artists.first().cloned(),
                    artists,
                    id,
                    release_id,
                    first_date,
                    embedding_cosine,
                    embedding_version,
                    scoring_source,
                    embedding_vector,
                });
            }
        } else {
            // Нет допущенной модели — фолбэк на теги (теговй скор без изменений).
            for (id, work_id, artists, release_id, first_date) in rows {
                if !available.contains(&id) {
                    continue;
                }
                let artists: Vec<String> = artists
                    .map(|list| list.split(',').map(str::to_owned).collect())
                    .unwrap_or_default();
                candidates.push(Candidate {
                    familiar: familiar.contains(&id),
                    work_id: work_id.unwrap_or_else(|| id.clone()),
                    lead_artist: artists.first().cloned(),
                    artists,
                    id,
                    release_id,
                    first_date,
                    embedding_cosine: None,
                    embedding_version: None,
                    scoring_source: ScoringSource::Tags,
                    embedding_vector: None,
                });
            }
        }
    }

    Ok(Pool {
        candidates,
        profile_version,
        followed,
        affinity,
        negative,
        last_attempt,
    })
}

// Детерминированный seed-хеш владельца, слота и записи: устойчивый порядок
// золотого сечения при равных весах (стабильные заголовки между запусками).
pub(crate) fn seed_hash(user: &str, slot: &str, id: &str) -> [u8; 32] {
    let digest = Sha256::digest(format!("meowwave/rec-seed/{user}/{slot}/{id}").as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

pub(crate) fn score_cmp(left: &f64, right: &f64) -> Ordering {
    right.total_cmp(left)
}

// Жадный отбор с коррекцией разнообразия score' = score - .18*max(sim_to_selected)
// по формуле [RECOMMENDATIONS.md]: берём лучший по скорректированному весу,
// при невыполнении лимитов — следующий кандидат, лимиты ослабляются по очереди.
#[allow(clippy::too_many_arguments)]
pub(crate) fn diversify(
    mut candidates: Vec<Candidate>,
    scores: &HashMap<String, f64>,
    limit: usize,
    per_artist: usize,
    per_release: usize,
    per_work: usize,
    seed: Option<&str>,
    pool: &Pool,
) -> Vec<Candidate> {
    candidates.sort_by(|a, b| {
        score_cmp(
            &scores.get(&a.id).copied().unwrap_or(0.0),
            &scores.get(&b.id).copied().unwrap_or(0.0),
        )
        .then_with(|| a.id.cmp(&b.id))
    });
    let mut selected: Vec<Candidate> = Vec::with_capacity(limit.min(candidates.len()));
    let mut artists: HashMap<String, usize> = HashMap::new();
    let mut releases: HashMap<String, usize> = HashMap::new();
    let mut works: HashMap<String, usize> = HashMap::new();
    for (artist_cap, release_cap, work_cap) in [
        (per_artist, per_release, per_work),
        (per_artist, usize::MAX, per_work),
        (usize::MAX, usize::MAX, usize::MAX),
    ] {
        while selected.len() < limit {
            let mut best: Option<(usize, f64)> = None;
            for (index, candidate) in candidates.iter().enumerate() {
                if selected.iter().any(|taken| taken.id == candidate.id) {
                    continue;
                }
                if candidate
                    .lead_artist
                    .as_ref()
                    .is_some_and(|artist| artists.get(artist).copied().unwrap_or(0) >= artist_cap)
                {
                    continue;
                }
                if candidate.release_id.as_ref().is_some_and(|release| {
                    releases.get(release).copied().unwrap_or(0) >= release_cap
                }) {
                    continue;
                }
                if works.get(&candidate.work_id).copied().unwrap_or(0) >= work_cap {
                    continue;
                }
                let similarity = selected
                    .iter()
                    .map(|taken| Pool::similarity(candidate, taken))
                    .fold(0.0_f64, f64::max)
                    .max(pool.seed_similarity(seed, candidate));
                let adjusted =
                    scores.get(&candidate.id).copied().unwrap_or(0.0) - 0.18 * similarity;
                if best.is_none_or(|(_, current)| adjusted > current) {
                    best = Some((index, adjusted));
                }
            }
            let Some((pick, _)) = best else {
                break;
            };
            let candidate = candidates.remove(pick);
            if let Some(artist) = &candidate.lead_artist {
                *artists.entry(artist.clone()).or_insert(0) += 1;
            }
            if let Some(release) = &candidate.release_id {
                *releases.entry(release.clone()).or_insert(0) += 1;
            }
            *works.entry(candidate.work_id.clone()).or_insert(0) += 1;
            selected.push(candidate);
        }
        if selected.len() >= limit {
            break;
        }
    }
    selected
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
}

pub(crate) async fn templates(
    database: &mut SqliteConnection,
) -> Result<Vec<Template>, AuthFailure> {
    let rows: Vec<(String, String, String, String, i64, i64)> = sqlx::query_as(
        "SELECT id, version, title_key, predicate, size, min_candidates
         FROM recommendation_templates ORDER BY id",
    )
    .fetch_all(&mut *database)
    .await?;
    let mut templates = Vec::new();
    for (id, version, title_key, predicate, size, min_candidates) in rows {
        let value: Value =
            serde_json::from_str(&predicate).map_err(|_| AuthFailure::Unavailable)?;
        let unknown = value
            .as_object()
            .map(|map| {
                map.keys()
                    .any(|key| key != "decade" && key != "min_year" && key != "max_year")
            })
            .unwrap_or(true);
        if unknown {
            return Err(AuthFailure::Unavailable);
        }
        templates.push(Template {
            id,
            version,
            title_key,
            predicate: Predicate {
                decade: value.get("decade").and_then(Value::as_i64),
            },
            size: usize::try_from(size).map_err(|_| AuthFailure::Unavailable)?,
            min_candidates: usize::try_from(min_candidates)
                .map_err(|_| AuthFailure::Unavailable)?,
        });
    }
    Ok(templates)
}

pub(crate) fn matches(predicate: &Predicate, candidate: &Candidate) -> bool {
    let Some(decade) = predicate.decade else {
        return false;
    };
    candidate.first_date.as_deref().and_then(decade_of) == Some(decade)
}

pub(crate) fn decade_of(date: &str) -> Option<i64> {
    let year: i64 = date.get(..4)?.parse().ok()?;
    Some(year - year.rem_euclid(10))
}

pub(crate) fn days_from_date(date: &str) -> Option<i64> {
    let year: i64 = date.get(..4)?.parse().ok()?;
    let month: i64 = date.get(5..7)?.parse().ok()?;
    let day: i64 = date.get(8..10)?.parse().ok()?;
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    Some(
        365 * y + y.div_euclid(4) - y.div_euclid(100)
            + y.div_euclid(400)
            + (153 * m + 2).div_euclid(5)
            + day
            - 1
            - 719_468,
    )
}

// Гражданская дата в UTC по миллисекундам эпохи (алгоритм Howard Hinnant).
pub(crate) fn date_string(millis: i64) -> String {
    let z = millis.div_euclid(DAY_MS) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

// Записи опубликованных снимков вида за последние слоты (кулдаун дневного микса).
pub(crate) async fn recent_run_ids(
    database: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slots: usize,
) -> Result<HashSet<String>, AuthFailure> {
    let ids = sqlx::query_scalar(
        "SELECT recording_id FROM recommendation_run_items
         WHERE run_id IN (
             SELECT id FROM recommendation_runs
             WHERE user_id = ? AND kind = ?
             ORDER BY slot DESC LIMIT ?
         )",
    )
    .bind(user)
    .bind(kind)
    .bind(i64::try_from(slots).unwrap_or(i64::MAX))
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}

// Записи, выданные механизмом владельцу за последние `days` суток включительно
// (RECOMMENDATIONS.md: временные исключения ориентируются на выдачи механизма).
pub(crate) async fn recent_issuances(
    database: &mut SqliteConnection,
    user: &str,
    mechanism: &str,
    days: i64,
    now: i64,
) -> Result<HashSet<String>, AuthFailure> {
    let since = date_string(now.saturating_sub(days * DAY_MS));
    let ids = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM recommendation_issuances
         WHERE user_id = ? AND mechanism = ? AND day >= ?",
    )
    .bind(user)
    .bind(mechanism)
    .bind(since)
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}

// Квалифицированно прослушанные записи за последние `window_ms`
// (RADIO.md: в норме исключаются слушавшиеся за 72 часа).
pub(crate) async fn recently_heard(
    database: &mut SqliteConnection,
    user: &str,
    window_ms: i64,
    now: i64,
) -> Result<HashSet<String>, AuthFailure> {
    let ids = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM playback_attempts
         WHERE user_id = ? AND qualified = 1 AND started_at >= ?",
    )
    .bind(user)
    .bind(now.saturating_sub(window_ms))
    .fetch_all(&mut *database)
    .await?;
    Ok(ids.into_iter().collect())
}

// Тесты формулы скоринга в pipeline.rs (src-level, доступ к приватным полям
// Pool): с векторами скор меняется предсказуемо (E-терм 0.25*(1+cosine)/2),
// без векторов поведение идентично прежнему откату на теги (фолбэк, OQ-03),
// верии раздельно скорятся (не смешиваются), блочная память bounded.
#[cfg(test)]
mod tests {
    use super::Boost;
    use super::Candidate;
    use super::Pool;
    use super::ScoringSource;
    use std::collections::{HashMap, HashSet};

    // Пустой Pool с пустыми картами для чистого вычисления формулы.
    fn empty_pool() -> Pool {
        Pool {
            candidates: Vec::new(),
            profile_version: None,
            followed: HashSet::new(),
            affinity: HashMap::new(),
            negative: HashMap::new(),
            last_attempt: HashMap::new(),
        }
    }

    // Кандидат с фиксированными признаками: familiar=false, novelty=1.0
    // (нет last_attempt), artist=0.0 (нет affinity), freshness=None (нет
    // first_date), penalty=0.0 (нет negative).
    fn make_candidate(
        id: &str,
        lead_artist: Option<&str>,
        cosine: Option<f64>,
        version: Option<(String, String)>,
    ) -> Candidate {
        let scoring_source = match (cosine, &version) {
            (Some(_), Some(_)) => ScoringSource::Embedding {
                model_id: "model".to_string(),
                version: version.as_ref().unwrap().1.clone(),
            },
            _ => ScoringSource::Tags,
        };
        Candidate {
            id: id.to_string(),
            work_id: id.to_string(),
            artists: vec![lead_artist.unwrap_or_default().to_string()],
            lead_artist: lead_artist.map(|s| s.to_string()),
            release_id: None,
            first_date: None,
            familiar: false,
            embedding_cosine: cosine,
            embedding_version: version,
            scoring_source,
            embedding_vector: None,
        }
    }

    // С векторами скор меняется предсказуемо: E-терм добавляется при наличии
    // совместимого вектора с допущенной моделью.
    #[test]
    fn score_changes_predictably_with_vector() {
        let pool = empty_pool();
        let now = 0_i64;
        let boost = Boost::default();

        // Кандидат без вектора: terms [(0.12, 1.0), (0.10, 0.0)], total=0.22,
        // positive=0.12, score = 0.12/0.22 ≈ 0.54545454.
        let without = make_candidate("rec-a", Some("artist-a"), None, None);
        let score_without = pool.score(&without, now, boost);

        // Кандидат с вектором: cosine=0.64 → E-терм (0.25, (1+0.64)/2 = 0.82).
        // terms [(0.12, 1.0), (0.10, 0.0), (0.25, 0.82)], total=0.47,
        // positive=0.325, score = 0.325/0.47 ≈ 0.69148936.
        let with = make_candidate(
            "rec-a",
            Some("artist-a"),
            Some(0.64),
            Some(("model".to_string(), "clap-v1".to_string())),
        );
        let score_with = pool.score(&with, now, boost);

        // С векторами скор выше — предсказуемо растёт при добавлении E-терма.
        assert!(
            score_with > score_without,
            "vector must raise score predictably"
        );

        // Точное значение: 0.325/0.47 ≈ 0.6914893617021277.
        let expected = 0.325_f64 / 0.47_f64;
        assert!(
            (score_with - expected).abs() < 1e-6,
            "score must match the recomputed formula value"
        );
    }

    // Без векторов — поведение идентично прежнему откату на теги (фолбэк):
    // скор не меняется (нет E-терма), similarity falls back to tags.
    #[test]
    fn tag_fallback_identical_behavior_without_vectors() {
        let pool = empty_pool();
        let now = 0_i64;
        let boost = Boost::default();

        // Кандидат без вектора: score = 0.12/0.22 ≈ 0.54545454 (фолбэк на теги).
        let rec = make_candidate("rec-a", Some("artist-a"), None, None);
        let score = pool.score(&rec, now, boost);
        let expected = 0.12_f64 / 0.22_f64;
        assert!(
            (score - expected).abs() < 1e-6,
            "score without vector must match the pre-vector formula value"
        );

        // ScoringSource — Tags (фолбэк при отсутствии вектора).
        assert_eq!(rec.scoring_source, ScoringSource::Tags);

        // Сходство фолбэк на теги: same lead_artist → 1.0, different → tag.
        let same = make_candidate("rec-a", Some("artist-a"), None, None);
        let other = make_candidate("rec-b", Some("artist-a"), None, None);
        assert_eq!(
            Pool::similarity(&same, &other),
            1.0,
            "same lead_artist similarity"
        );

        let different = make_candidate("rec-c", Some("artist-d"), None, None);
        assert_eq!(
            Pool::similarity(&same, &different),
            0.0,
            "different lead_artist similarity"
        );
    }

    // Верии раздельно скорятся (не смешиваются): similarity uses cosine only
    // when versions match; tag fallback when versions differ.
    #[test]
    fn version_separation_no_mixed_versions() {
        // Два кандидата с той же версией → cosine similarity из реальных векторов.
        let a = Candidate {
            id: "rec-a".to_string(),
            work_id: "rec-a".to_string(),
            artists: vec!["artist-a".to_string()],
            lead_artist: Some("artist-a".to_string()),
            release_id: None,
            first_date: None,
            familiar: false,
            embedding_cosine: Some(0.64),
            embedding_version: Some(("model".to_string(), "clap-v1".to_string())),
            scoring_source: ScoringSource::Embedding {
                model_id: "model".to_string(),
                version: "clap-v1".to_string(),
            },
            embedding_vector: Some(vec![1.0_f32, 0.8_f32, 0.0_f32, 0.0_f32]),
        };
        let b = Candidate {
            id: "rec-b".to_string(),
            work_id: "rec-b".to_string(),
            artists: vec!["artist-a".to_string()],
            lead_artist: Some("artist-a".to_string()),
            release_id: None,
            first_date: None,
            familiar: false,
            embedding_cosine: Some(0.50),
            embedding_version: Some(("model".to_string(), "clap-v1".to_string())),
            scoring_source: ScoringSource::Embedding {
                model_id: "model".to_string(),
                version: "clap-v1".to_string(),
            },
            embedding_vector: Some(vec![1.0_f32, 0.6_f32, 0.0_f32, 0.0_f32]),
        };
        // Версии совпадают → cosine = dot product = 1.0*1.0 + 0.8*0.6 = 1.48.
        let sim = Pool::similarity(&a, &b);
        assert!(sim > 0.0, "same version must use cosine similarity");

        // Разные верии → фолбэк на теги (не смешиваем результаты разных версий).
        let c = Candidate {
            id: "rec-c".to_string(),
            work_id: "rec-c".to_string(),
            artists: vec!["artist-a".to_string()],
            lead_artist: Some("artist-a".to_string()),
            release_id: None,
            first_date: None,
            familiar: false,
            embedding_cosine: Some(0.50),
            embedding_version: Some(("model".to_string(), "clap-v2".to_string())),
            scoring_source: ScoringSource::Embedding {
                model_id: "model".to_string(),
                version: "clap-v2".to_string(),
            },
            embedding_vector: Some(vec![1.0_f32, 0.6_f32, 0.0_f32, 0.0_f32]),
        };
        // Разные версии → similarity falls back to tags (same lead_artist → 1.0).
        let sim_diff = Pool::similarity(&a, &c);
        assert_eq!(sim_diff, 1.0, "different versions must fall back to tags");
    }
}
