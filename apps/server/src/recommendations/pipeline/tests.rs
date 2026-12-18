// Scoring regression tests: embedding term, tag fallback and version separation.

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
        tags: HashMap::new(),
        negative_tags: HashMap::new(),
        radio: None,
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
        release_group_id: None,
        first_date: None,
        familiar: false,
        liked: false,
        downloaded: false,
        source_quality: 0.0,
        tags: HashMap::new(),
        recording_tags: HashSet::new(),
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

    // Кандидат без вектора: terms [(0.12, 1.0), (0.10, 0.0)], total=0.22,
    // positive=0.12, score = 0.12/0.22 ≈ 0.54545454.
    let without = make_candidate("rec-a", Some("artist-a"), None, None);
    let score_without = pool.score(&without, now);

    // Кандидат с вектором: cosine=0.64 → E-терм (0.25, (1+0.64)/2 = 0.82).
    // terms [(0.12, 1.0), (0.10, 0.0), (0.25, 0.82)], total=0.47,
    // positive=0.325, score = 0.325/0.47 ≈ 0.69148936.
    let with = make_candidate(
        "rec-a",
        Some("artist-a"),
        Some(0.64),
        Some(("model".to_string(), "clap-v1".to_string())),
    );
    let score_with = pool.score(&with, now);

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

    // Кандидат без вектора: score = 0.12/0.22 ≈ 0.54545454 (фолбэк на теги).
    let rec = make_candidate("rec-a", Some("artist-a"), None, None);
    let score = pool.score(&rec, now);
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
        release_group_id: None,
        first_date: None,
        familiar: false,
        liked: false,
        downloaded: false,
        source_quality: 0.0,
        tags: HashMap::new(),
        recording_tags: HashSet::new(),
        embedding_cosine: Some(0.64),
        embedding_version: Some(("model".to_string(), "clap-v1".to_string())),
        scoring_source: ScoringSource::Embedding {
            model_id: "model".to_string(),
            version: "clap-v1".to_string(),
        },
        embedding_vector: Some(vec![1.0_f32, 0.0_f32, 0.0_f32, 0.0_f32]),
    };
    let b = Candidate {
        id: "rec-b".to_string(),
        work_id: "rec-b".to_string(),
        artists: vec!["artist-a".to_string()],
        lead_artist: Some("artist-a".to_string()),
        release_id: None,
        release_group_id: None,
        first_date: None,
        familiar: false,
        liked: false,
        downloaded: false,
        source_quality: 0.0,
        tags: HashMap::new(),
        recording_tags: HashSet::new(),
        embedding_cosine: Some(0.50),
        embedding_version: Some(("model".to_string(), "clap-v1".to_string())),
        scoring_source: ScoringSource::Embedding {
            model_id: "model".to_string(),
            version: "clap-v1".to_string(),
        },
        embedding_vector: Some(vec![0.8_f32, 0.6_f32, 0.0_f32, 0.0_f32]),
    };
    // Identical model/version: exact cosine = 0.8.
    let sim = Pool::similarity(&a, &b);
    assert!((sim - 0.8).abs() < 1e-6);

    // Разные верии → фолбэк на теги (не смешиваем результаты разных версий).
    let c = Candidate {
        id: "rec-c".to_string(),
        work_id: "rec-c".to_string(),
        artists: vec!["artist-a".to_string()],
        lead_artist: Some("artist-a".to_string()),
        release_id: None,
        release_group_id: None,
        first_date: None,
        familiar: false,
        liked: false,
        downloaded: false,
        source_quality: 0.0,
        tags: HashMap::new(),
        recording_tags: HashSet::new(),
        embedding_cosine: Some(0.50),
        embedding_version: Some(("model".to_string(), "clap-v2".to_string())),
        scoring_source: ScoringSource::Embedding {
            model_id: "model".to_string(),
            version: "clap-v2".to_string(),
        },
        embedding_vector: Some(vec![0.8_f32, 0.6_f32, 0.0_f32, 0.0_f32]),
    };
    // Разные версии → similarity falls back to tags (same lead_artist → 1.0).
    let sim_diff = Pool::similarity(&a, &c);
    assert_eq!(sim_diff, 1.0, "different versions must fall back to tags");
}

#[test]
fn thematic_recording_evidence_is_not_inferred_from_artist_tags() {
    let mut candidate = make_candidate("track", Some("artist"), None, None);
    candidate.tags.insert("instrumental".into(), 1.0);
    let predicate = super::Predicate {
        recording_tags_any: vec!["instrumental".into()],
        ..Default::default()
    };
    assert!(!super::matches(&predicate, &candidate));
    candidate.recording_tags.insert("instrumental".into());
    assert!(super::matches(&predicate, &candidate));

    let rock = super::Predicate {
        decade: Some(2000),
        tags_any: vec!["rock".into()],
        preferred_tags: vec!["alternative rock".into()],
        excluded_tags: vec!["live".into()],
        ..Default::default()
    };
    candidate.tags.insert("rock".into(), 1.0);
    assert!(!super::matches(&rock, &candidate));
    candidate.first_date = Some("2005-01-01".into());
    assert!(super::matches(&rock, &candidate));
    let before = super::template_match(&rock, &candidate);
    candidate.tags.insert("alternative rock".into(), 1.0);
    assert!(super::template_match(&rock, &candidate) > before);
    candidate.tags.insert("live".into(), 1.0);
    assert!(!super::matches(&rock, &candidate));
}

#[test]
fn measured_themes_preserve_year_genre_and_recording_evidence() {
    use super::{assess, templates::Measurement, Predicate, ThemeMatch};
    use meowwave_native_music::catalog_snapshot::signals::AudioFeatures;

    let mut track = make_candidate("track", Some("artist"), None, None);
    let features = AudioFeatures {
        energy: Some(0.0),
        ..Default::default()
    };
    let rule = Predicate {
        decade: Some(2010),
        tags_any: vec!["electronic".into()],
        recording_tags_any: vec!["calm".into()],
        excluded_tags: vec!["live".into()],
        measurement: Some(Measurement::EnergyLow),
        ..Default::default()
    };
    assert_eq!(assess(&rule, &track, Some(&features)), ThemeMatch::Missing);
    track.first_date = Some("2015-01-01".into());
    assert_eq!(assess(&rule, &track, Some(&features)), ThemeMatch::Missing);
    track.tags.insert("electronic".into(), 1.0);
    assert_eq!(assess(&rule, &track, None), ThemeMatch::Missing);
    assert_eq!(assess(&rule, &track, Some(&features)), ThemeMatch::Measured);
    track.tags.insert("live".into(), 1.0);
    assert_eq!(assess(&rule, &track, Some(&features)), ThemeMatch::Rejected);
}

#[test]
fn daily_membership_distinguishes_taste_from_catalog_novelty() {
    let mut pool = empty_pool();
    pool.followed.insert("followed".into());
    pool.tags.insert("rock".into(), 1.0);
    pool.negative.insert("hidden".into(), 1.0);
    let mut known = make_candidate("known", Some("unrelated"), None, None);
    known.familiar = true;
    let artist = make_candidate("artist", Some("followed"), None, None);
    let mut similar = make_candidate("tag", Some("other"), None, None);
    similar.tags.insert("rock".into(), 1.0);
    let near = make_candidate(
        "near",
        Some("other"),
        Some(0.99),
        Some(("model".into(), "v1".into())),
    );
    let wrong = make_candidate(
        "wrong",
        Some("other"),
        Some(-0.9),
        Some(("model".into(), "v1".into())),
    );
    let mut recent = make_candidate("recent", Some("unrelated"), None, None);
    recent.first_date = Some("2026-12-17".into());
    recent.source_quality = 1.0;
    let hidden = make_candidate("hidden", Some("followed"), None, None);
    let candidates = [known, artist, similar, near, wrong, recent, hidden];
    let cal = super::Calibration::measure(&candidates, None);
    let can_use = |i: usize| pool.daily_relevance(&candidates[i], &cal, false);
    assert_eq!(
        (0..7).map(can_use).collect::<Vec<_>>(),
        [true, true, true, true, false, false, false]
    );
    // The earlier quality/novelty-only baseline gives the unrelated new
    // track a positive score; the new membership check refuses to pad.
    assert!(pool.score(&candidates[5], 1_797_511_200_000) > 0.2);
    let cold = super::Calibration::measure(&[], None);
    assert!(empty_pool().daily_relevance(&candidates[5], &cold, false));
}
