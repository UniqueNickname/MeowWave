// Bounded SQL reads and owner-specific, version-isolated reference vectors.
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

use super::{Candidate, ScoringSource, EMBEDDING_BLOCK};
use crate::auth::AuthFailure;

pub(super) use crate::vector_math::cosine;
use crate::vector_math::decode;

async fn load_block(
    db: &mut SqliteConnection,
    ids: &[String],
    model: &str,
    version: &str,
    dim: usize,
) -> Result<HashMap<String, Vec<f32>>, AuthFailure> {
    if ids.len() > EMBEDDING_BLOCK {
        return Err(AuthFailure::Unavailable);
    }
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let placeholders = vec!["?"; ids.len()].join(", ");
    let mut query = sqlx::query_as::<_, (String, Vec<u8>)>(sqlx::AssertSqlSafe(format!(
        "SELECT e.recording_id, e.vector FROM embeddings e
         JOIN embedding_models m ON m.id = e.model_id AND m.version = e.version
         WHERE e.model_id = ? AND e.version = ? AND e.dim = ?
           AND m.status = 'allowed' AND m.dim = e.dim AND e.trust = 1
           AND e.recording_id IN ({placeholders})"
    )))
    .bind(model)
    .bind(version)
    .bind(dim as i64);
    for id in ids {
        query = query.bind(id);
    }
    let rows = query.fetch_all(&mut *db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, blob)| decode(&blob, dim).map(|vector| (id, vector)))
        .collect())
}

pub(super) struct ModelProfile {
    model: String,
    version: String,
    dim: usize,
    centroids: Vec<Vec<f32>>,
}

pub(super) struct ControlScores {
    pub(super) model: String,
    pub(super) version: String,
    pub(super) scores: Vec<f64>,
}

pub(super) async fn control_scores(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    seed: &str,
) -> Result<Option<ControlScores>, AuthFailure> {
    let sample = async {
        // A separate bounded control is not the nearest top-K. In a sparse
        // catalog it can have no vectors; the policy then abstains.
        let mut ids = super::discovery::sample(db, 96, 1_000).await?;
        ids.retain(|id| id != seed);
        let batch = load_block(db, &ids, &profile.model, &profile.version, profile.dim).await?;
        let compatible: Vec<_> = ids
            .into_iter()
            .filter(|id| batch.contains_key(id))
            .collect();
        let source = serde_json::to_string(&compatible).map_err(|_| AuthFailure::Unavailable)?;
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT r.id, coalesce(r.work_id,r.id)
             FROM json_each(?) j JOIN recordings r ON r.id=j.value AND r.merged_to IS NULL
             WHERE r.id != ? AND (r.work_id IS NULL OR r.work_id IS NOT (SELECT work_id FROM recordings WHERE id=?))
             ORDER BY r.id",
        )
        .bind(source).bind(seed).bind(seed)
        .fetch_all(db).await?;
        let mut works = HashSet::new();
        let scores = rows
            .into_iter()
            .filter(|(_, work)| works.insert(work.clone()))
            .filter_map(|(id, _)| batch.get(&id).and_then(|v| profile.similarity(v)))
            .collect();
        Ok(Some(ControlScores {
            model: profile.model.clone(),
            version: profile.version.clone(),
            scores,
        }))
    };
    tokio::time::timeout(std::time::Duration::from_millis(350), sample)
        .await
        .unwrap_or(Ok(None))
}

pub(in crate::recommendations) struct AcousticReference {
    pub(in crate::recommendations) id: String,
    profile: ModelProfile,
}

impl AcousticReference {
    pub(super) fn into_profile(self) -> ModelProfile {
        self.profile
    }
}

pub(in crate::recommendations) async fn acoustic_references(
    db: &mut SqliteConnection,
    owner: &str,
    now: i64,
) -> Result<Option<Vec<(AcousticReference, Vec<String>)>>, AuthFailure> {
    acoustic_references_excluding(db, owner, now, &HashSet::new()).await
}

pub(in crate::recommendations) async fn acoustic_references_excluding(
    db: &mut SqliteConnection,
    owner: &str,
    now: i64,
    excluded: &HashSet<&str>,
) -> Result<Option<Vec<(AcousticReference, Vec<String>)>>, AuthFailure> {
    let Some(models) = crate::sync::taste_collection_models(db, owner, now).await? else {
        return Ok(None);
    };
    // Only one validated model/revision for an entire publication. A
    // metadata centroid or a second embedding space never fills this pool.
    let Some(model) = models.first() else {
        return Ok(Some(Vec::new()));
    };
    let mut directions = model.collection_directions().collect::<Vec<_>>();
    directions.sort_by(|a, b| b.2.total_cmp(&a.2).then(a.0.cmp(b.0)));
    let profile = ModelProfile {
        model: model.model.clone(),
        version: model.version.clone(),
        dim: model.dim,
        centroids: directions.iter().map(|d| d.1.to_vec()).collect(),
    };
    let groups = vector_search::nearest_per_direction(db, &profile, owner, excluded).await?;
    // Valid profile directions are unit vectors; a corrupt vector must not
    // shift a different group's results onto a personal mix.
    if groups.len() != directions.len() {
        return Err(AuthFailure::Unavailable);
    }
    Ok(Some(
        directions
            .into_iter()
            .zip(groups)
            .map(|((id, centroid, _), candidates)| {
                (
                    AcousticReference {
                        id: id.into(),
                        profile: ModelProfile {
                            model: profile.model.clone(),
                            version: profile.version.clone(),
                            dim: profile.dim,
                            centroids: vec![centroid.to_vec()],
                        },
                    },
                    candidates,
                )
            })
            .collect(),
    ))
}

pub(super) async fn taste_profiles(
    db: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<Vec<ModelProfile>, AuthFailure> {
    let profiles = crate::sync::taste_cluster_models(db, user, now).await?;
    Ok(profiles
        .into_iter()
        .map(|profile| ModelProfile {
            model: profile.model.clone(),
            version: profile.version.clone(),
            dim: profile.dim,
            centroids: profile.centroids(),
        })
        .collect())
}

pub(super) async fn profiles(
    db: &mut SqliteConnection,
    references: &[(String, f64)],
) -> Result<Vec<ModelProfile>, AuthFailure> {
    if references.is_empty() {
        return Ok(Vec::new());
    }
    let models: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT id, version, dim FROM embedding_models
         WHERE status = 'allowed' ORDER BY updated_at DESC, id, version LIMIT 4",
    )
    .fetch_all(&mut *db)
    .await?;
    let mut profiles = Vec::new();
    for (model, version, dim) in models {
        let dim = dim as usize;
        if !(1..=2048).contains(&dim) {
            continue;
        }
        let mut centroids = Vec::new();
        for block in references.chunks(EMBEDDING_BLOCK) {
            let ids = block.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
            let mut vectors = load_block(db, &ids, &model, &version, dim).await?;
            for (id, weight) in block {
                if let Some(vector) = vectors.remove(id) {
                    add_reference(&mut centroids, vector, *weight as f32);
                }
            }
        }
        if !centroids.is_empty() {
            profiles.push(ModelProfile {
                model,
                version,
                dim,
                centroids,
            });
        }
    }
    Ok(profiles)
}

fn add_reference(centroids: &mut Vec<Vec<f32>>, vector: Vec<f32>, weight: f32) {
    let nearest = centroids
        .iter()
        .enumerate()
        .filter_map(|(index, centroid)| cosine(centroid, &vector).map(|score| (index, score)))
        .max_by(|(_, a), (_, b)| a.total_cmp(b));
    if let Some((index, score)) = nearest {
        if score >= 0.65 {
            for (total, x) in centroids[index].iter_mut().zip(vector) {
                *total += x * weight;
            }
            return;
        }
    }
    if centroids.len() < 5 {
        centroids.push(vector.into_iter().map(|x| x * weight).collect());
    }
}

impl ModelProfile {
    fn similarity(&self, vector: &[f32]) -> Option<f64> {
        self.centroids
            .iter()
            .filter_map(|centroid| cosine(centroid, vector))
            .reduce(f64::max)
    }
}

pub(super) async fn apply(
    db: &mut SqliteConnection,
    candidates: &mut [Candidate],
    profiles: &[ModelProfile],
) -> Result<(), AuthFailure> {
    for profile in profiles {
        for block in candidates.chunks_mut(EMBEDDING_BLOCK) {
            let ids: Vec<String> = block
                .iter()
                .filter(|c| c.embedding_cosine.is_none())
                .map(|c| c.id.clone())
                .collect();
            let mut vectors =
                load_block(db, &ids, &profile.model, &profile.version, profile.dim).await?;
            for candidate in block {
                let Some(vector) = vectors.remove(&candidate.id) else {
                    continue;
                };
                let Some(value) = profile.similarity(&vector) else {
                    continue;
                };
                candidate.embedding_cosine = Some(value);
                candidate.embedding_version =
                    Some((profile.model.clone(), profile.version.clone()));
                candidate.scoring_source = ScoringSource::Embedding {
                    model_id: profile.model.clone(),
                    version: profile.version.clone(),
                };
                candidate.embedding_vector = Some(vector);
            }
        }
        if candidates.iter().all(|c| c.embedding_cosine.is_some()) {
            break;
        }
    }
    Ok(())
}

#[path = "vector_search.rs"]
mod vector_search;

use vector_search::{nearest, Nearest};

pub(super) async fn append_neighbors(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    ids: &mut Vec<String>,
    seen: &HashSet<String>,
    user: &str,
    total_limit: usize,
) -> Result<(), AuthFailure> {
    let excluded = ids.iter().chain(seen).map(String::as_str).collect();
    match nearest(db, profile, &excluded, Some(user)).await? {
        Nearest::Complete(neighbors) => {
            ids.truncate(total_limit.saturating_sub(neighbors.len()));
            ids.extend(neighbors.into_iter().take(total_limit));
        }
        Nearest::Fallback(reason) => {
            // Never pass an ID prefix off as a full-catalog top-K.
            eprintln!(
                "Recommendations vector search: {reason:?}; using the existing candidate pool"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_separate_centroids_for_distinct_tastes() {
        let mut centroids = Vec::new();
        add_reference(&mut centroids, vec![1.0, 0.0], 1.0);
        add_reference(&mut centroids, vec![0.0, 1.0], 0.5);
        add_reference(&mut centroids, vec![0.98, 0.02], 0.25);
        assert_eq!(centroids.len(), 2);
        let profile = ModelProfile {
            model: "fixture".into(),
            version: "1".into(),
            dim: 2,
            centroids,
        };
        assert!(profile.similarity(&[1.0, 0.0]).unwrap() > 0.99);
        assert_eq!(profile.similarity(&[0.0, 1.0]), Some(1.0));
    }

    #[test]
    fn cosine_has_correct_geometry() {
        assert!((cosine(&[1.0, 0.0], &[0.8, 0.6]).unwrap() - 0.8).abs() < 1e-6);
        assert_eq!(cosine(&[1.0, 0.0], &[0.0, 1.0]), Some(0.0));
        assert_eq!(cosine(&[1.0], &[-1.0]), Some(-1.0));
        assert_eq!(cosine(&[2.0], &[3.0]), Some(1.0));
        assert_eq!(cosine(&[0.0], &[1.0]), None);
        assert_eq!(cosine(&[f32::NAN], &[1.0]), None);
        assert_eq!(cosine(&[1.0], &[1.0, 2.0]), None);
    }

    #[tokio::test]
    async fn sql_loader_is_bounded_and_only_reads_requested_ids() {
        let mut db = <SqliteConnection as sqlx::Connection>::connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE embedding_models (id TEXT, version TEXT, dim INTEGER, status TEXT);
             CREATE TABLE embeddings (recording_id TEXT, model_id TEXT, version TEXT, dim INTEGER, vector BLOB, trust INTEGER);
             INSERT INTO embedding_models VALUES ('m', 'v', 1, 'allowed');
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 1000)
             INSERT INTO embeddings SELECT CAST(i AS TEXT), 'm', 'v', 1, x'0000803f', 1 FROM n;"
        ).execute(&mut db).await.unwrap();
        let ids: Vec<String> = (1..=251).map(|i| i.to_string()).collect();
        assert!(load_block(&mut db, &ids, "m", "v", 1).await.is_err());
        let mut total = 0;
        for chunk in ids.chunks(EMBEDDING_BLOCK) {
            let loaded = load_block(&mut db, chunk, "m", "v", 1).await.unwrap();
            assert_eq!(loaded.len(), chunk.len());
            assert!(loaded.keys().all(|id| chunk.contains(id)));
            total += loaded.len();
        }
        assert_eq!(total, 251);
        sqlx::query("UPDATE embeddings SET trust = 0 WHERE recording_id = '1'")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(load_block(&mut db, &ids[..1], "m", "v", 1)
            .await
            .unwrap()
            .is_empty());
        sqlx::query("UPDATE embeddings SET trust = 1 WHERE recording_id = '1'")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("UPDATE embedding_models SET status = 'disabled'")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(load_block(&mut db, &ids[..1], "m", "v", 1)
            .await
            .unwrap()
            .is_empty());
    }
}

#[cfg(test)]
#[path = "quality_baseline.rs"]
mod quality_baseline;
