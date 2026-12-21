//! Synthetic v1 benchmark over the current retrieval, scoring and diversity code.
//! Labels are fixture annotations, not real-world judgments or cosine thresholds.

use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

use serde_json::json;
use sqlx::Connection;

use super::vector_search::exact;
use super::{apply, profiles, Candidate, Nearest, ScoringSource, SqliteConnection};
use crate::recommendations::{
    models::SeedKind,
    pipeline::{
        radio::Neighborhood,
        ranking::{diversify_after, Limits},
        Pool,
    },
};

const TARGET: usize = 8;
const SEED: &str = "seed";
const DIM: usize = 4;
const EARLY: [&str; 4] = ["r0005", "r0010", "r0015", "r0020"];
const LATE: [&str; 4] = ["r2010", "r2020", "r2030", "r2040"];
const REPEATS: usize = 21;

async fn fixture(direction: usize) -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "CREATE TABLE recordings (id TEXT PRIMARY KEY, merged_to TEXT);
         CREATE TABLE embedding_models (id TEXT, version TEXT, dim INTEGER, status TEXT, updated_at INTEGER);
         CREATE TABLE embeddings (recording_id TEXT, model_id TEXT, version TEXT, dim INTEGER,
                                  vector BLOB, trust INTEGER, PRIMARY KEY(recording_id,model_id,version));
         CREATE TABLE recommendation_credits (recording_id TEXT, artist_id TEXT, role TEXT);
         CREATE TABLE disliked_artists (user_id TEXT, artist_id TEXT);
         CREATE INDEX embedding_space ON embeddings(model_id,version,dim,trust,recording_id);
         INSERT INTO embedding_models VALUES ('baseline','v1',4,'allowed',1);
         WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<2050)
         INSERT INTO recordings SELECT printf('r%04d',i),NULL FROM n;
         INSERT INTO recordings VALUES ('seed',NULL), ('different-version',NULL), ('untrusted',NULL),
                                       ('merged','r0001'), ('nonfinite',NULL);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let vector = |first: f32, second: f32| {
        let coords = if direction == 0 {
            [first, second, 0.0, 0.0]
        } else {
            [second, first, 0.0, 0.0]
        };
        coords
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>()
    };
    let exact = vector(1.0, 0.0);
    let late = vector(0.99, 0.05);
    let early = vector(0.94, 0.34);
    let broad = vector(0.34, 0.94);
    sqlx::query(
        "INSERT INTO embeddings
         SELECT id,'baseline',CASE WHEN id='different-version' THEN 'v2' ELSE 'v1' END,4,
                CASE
                 WHEN id IN ('r2010','r2020','r2030','r2040') THEN ?
                 WHEN id IN ('r0005','r0010','r0015','r0020') THEN ?
                 WHEN id='nonfinite' THEN x'0000c07f000000000000000000000000'
                 WHEN substr(id,1,1)='r' THEN ?
                 ELSE ? END,
                 CASE WHEN id='untrusted' THEN 0 ELSE 1 END
         FROM recordings",
    )
    .bind(late)
    .bind(early)
    .bind(broad)
    .bind(exact)
    .execute(&mut db)
    .await
    .unwrap();
    db
}

fn candidate(id: String) -> Candidate {
    let index: usize = id.trim_start_matches('r').parse().unwrap_or(0);
    let artist = if index <= 2 {
        "seed-artist".to_owned()
    } else {
        format!("artist-{}", index % 61)
    };
    let same_tag = index <= 2;
    Candidate {
        work_id: id.clone(),
        id,
        artists: vec![artist.clone()],
        lead_artist: Some(artist),
        release_id: None,
        release_group_id: None,
        first_date: None,
        familiar: false,
        liked: false,
        downloaded: false,
        source_quality: 0.5,
        tags: HashMap::from([(if same_tag { "example-a" } else { "example-b" }.into(), 1.0)]),
        recording_tags: HashSet::new(),
        embedding_cosine: None,
        embedding_version: None,
        embedding_vector: None,
        scoring_source: ScoringSource::Tags,
    }
}

fn rank(mut candidates: Vec<Candidate>, current: bool) -> Vec<Candidate> {
    let pool = Pool {
        candidates: Vec::new(),
        profile_version: None,
        followed: HashSet::from(["seed-artist".into()]),
        affinity: HashMap::new(),
        negative: HashMap::new(),
        last_attempt: HashMap::new(),
        tags: HashMap::new(),
        negative_tags: HashMap::new(),
        radio: Some(Neighborhood {
            kind: SeedKind::Recording,
            seed_id: SEED.into(),
            artists: vec!["seed-artist".into()],
            neighbors: HashSet::new(),
            external_tracks: Vec::new(),
            recording_tags: HashSet::new(),
            control_scores: None,
            tags: HashMap::from([("example-a".into(), 1.0)]),
        }),
    };
    let calibration = pool.station_calibration(&candidates);
    let scores: HashMap<_, _> = candidates
        .iter()
        .filter_map(|c| {
            let score = if current {
                pool.station_score(c, 0, pool.radio_relevance(c, &calibration)?)
            } else {
                pool.score(c, 0)
            };
            Some((c.id.clone(), score))
        })
        .collect();
    candidates.retain(|c| scores.contains_key(&c.id));
    diversify_after(
        candidates,
        &scores,
        TARGET,
        Limits {
            artist: 2,
            release: 1,
            work: 1,
        },
        &[],
    )
}

fn report(
    direction: usize,
    channel: &str,
    ids: &[String],
    eligible: &[Candidate],
    issued: &[Candidate],
    elapsed: &[f64],
) -> serde_json::Value {
    let relevant = |id: &str| EARLY.contains(&id) || LATE.contains(&id);
    let selected_hits = issued.iter().filter(|c| relevant(&c.id)).count();
    let retrieved_hits = ids.iter().filter(|c| relevant(c)).count();
    let sourced = eligible
        .iter()
        .filter(|c| matches!(c.scoring_source, ScoringSource::Embedding { .. }))
        .count();
    let issued_sourced = issued
        .iter()
        .filter(|c| matches!(c.scoring_source, ScoringSource::Embedding { .. }))
        .count();
    let unique_artists = issued
        .iter()
        .filter_map(|c| c.lead_artist.as_deref())
        .collect::<HashSet<_>>()
        .len();
    let cosine = eligible
        .iter()
        .filter_map(|c| c.embedding_cosine)
        .collect::<Vec<_>>();
    let mut times = elapsed.to_vec();
    times.sort_by(f64::total_cmp);
    let at = |percent: usize| times[(times.len() * percent).div_ceil(100) - 1];
    json!({
        "fixture": "recommendations-baseline-v1",
        "seed_cohort": direction,
        "channel": channel,
        "signal_space": if sourced > 0 { Some("baseline/v1") } else { None },
        "vector_dim": DIM,
        "catalog_recordings": 2055,
        "labelled_relevant": EARLY.len()+LATE.len(),
        "requested": TARGET,
        "retrieved": ids.len(),
        "eligible": eligible.len(),
        "issued": issued.len(),
        "retrieval_recall": retrieved_hits as f64 / (EARLY.len()+LATE.len()) as f64,
        "precision_issued": (!issued.is_empty()).then(|| selected_hits as f64 / issued.len() as f64),
        "relevance_at_target": selected_hits as f64 / TARGET as f64,
        "compatible_in_pool": sourced,
        "embedding_in_issued": issued_sourced,
        "late_retrieved": ids.iter().filter(|id| LATE.contains(&id.as_str())).count(),
        "unique_artists": unique_artists,
        "cosine_min": cosine.iter().copied().min_by(f64::total_cmp),
        "cosine_max": cosine.iter().copied().max_by(f64::total_cmp),
        "elapsed_ms": {"first":elapsed[0],"p50":at(50),"p95":at(95)},
        "scope": if channel.starts_with("current_") {
            "in-memory ranking only; no retrieval, HTTP, inference or external services"
        } else {
            "historical measurement scope; retrieval included only for trusted"
        }
    })
}

#[tokio::test]
async fn quality_baseline_uses_compatible_vectors_and_measures_fallback() {
    for direction in 0..2 {
        let mut db = fixture(direction).await;
        let reference = profiles(&mut db, &[(SEED.into(), 1.0)]).await.unwrap();
        assert_eq!(reference.len(), 1);
        let exclude = HashSet::from([SEED]);
        let mut times = Vec::new();
        let mut fallback_times = Vec::new();
        let mut current_rank_times = Vec::new();
        let mut current_fallback_rank_times = Vec::new();
        for iteration in 0..REPEATS {
            let start = Instant::now();
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            let Nearest::Complete(ids) = exact(&mut db, &reference[0], &exclude, None, deadline)
                .await
                .unwrap()
            else {
                panic!("synthetic benchmark must finish the complete scan");
            };
            let mut pool = ids.iter().cloned().map(candidate).collect::<Vec<_>>();
            apply(&mut db, &mut pool, &reference).await.unwrap();
            let issued = rank(pool.clone(), false);
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            // Identical candidate set isolates scoring fallback from retrieval.
            let start = Instant::now();
            let fallback = ids.iter().cloned().map(candidate).collect::<Vec<_>>();
            let issued_fallback = rank(fallback.clone(), false);
            fallback_times.push(start.elapsed().as_secs_f64() * 1000.0);
            // These two timings cover rank only. Keep the legacy measurements
            // above comparable with the original baseline, including retrieval
            // for the trusted channel.
            let start = Instant::now();
            let current = rank(pool.clone(), true);
            current_rank_times.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = Instant::now();
            let current_fallback = rank(fallback.clone(), true);
            current_fallback_rank_times.push(start.elapsed().as_secs_f64() * 1000.0);
            if iteration + 1 == REPEATS {
                assert!(!ids.is_empty());
                assert_eq!(ids.iter().collect::<HashSet<_>>().len(), ids.len());
                for bad in [
                    SEED,
                    "different-version",
                    "untrusted",
                    "merged",
                    "nonfinite",
                ] {
                    assert!(!ids.iter().any(|id| id == bad));
                }
                assert!(EARLY
                    .iter()
                    .chain(&LATE)
                    .all(|want| ids.iter().any(|id| id == want)));
                assert!(pool.iter().all(|c| c.embedding_cosine.is_some()));
                assert!(fallback.iter().all(|c| c.embedding_cosine.is_none()));
                assert_eq!(issued.len(), TARGET);
                assert_eq!(issued_fallback.len(), TARGET);
                let hits = |items: &[Candidate]| {
                    items
                        .iter()
                        .filter(|c| EARLY.contains(&c.id.as_str()) || LATE.contains(&c.id.as_str()))
                        .count()
                };
                let old_hits = hits(&issued);
                let current_hits = hits(&current);
                assert_eq!(current.len(), TARGET);
                assert_eq!(current_hits, EARLY.len() + LATE.len());
                assert!(current_hits >= old_hits);
                assert!(current_fallback
                    .iter()
                    .all(|item| !matches!(item.scoring_source, ScoringSource::Embedding { .. })));
                println!("ranking comparison: seed={direction}, legacy={old_hits}/{TARGET}, current={current_hits}/{TARGET}, selected={}",current.len());
                println!(
                    "{}",
                    report(direction, "trusted", &ids, &pool, &issued, &times)
                );
                println!(
                    "{}",
                    report(
                        direction,
                        "metadata_same_pool",
                        &ids,
                        &fallback,
                        &issued_fallback,
                        &fallback_times
                    )
                );
                println!(
                    "{}",
                    report(
                        direction,
                        "current_trusted",
                        &ids,
                        &pool,
                        &current,
                        &current_rank_times
                    )
                );
                println!(
                    "{}",
                    report(
                        direction,
                        "current_metadata_same_pool",
                        &ids,
                        &fallback,
                        &current_fallback,
                        &current_fallback_rank_times
                    )
                );
            }
        }
    }
}
