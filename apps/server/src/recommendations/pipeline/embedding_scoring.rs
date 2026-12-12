// Bounded SQL reads and owner-specific, version-isolated reference vectors.
use sqlx::SqliteConnection;
use std::collections::HashMap;

use super::{Candidate, ScoringSource, EMBEDDING_BLOCK};
use crate::auth::AuthFailure;

pub(super) fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.is_empty() || a.len() != b.len() {
        return None;
    }
    let (mut dot, mut aa, mut bb) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (f64::from(x), f64::from(y));
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        dot += x * y;
        aa += x * x;
        bb += y * y;
    }
    if aa == 0.0 || bb == 0.0 {
        return None;
    }
    Some((dot / (aa.sqrt() * bb.sqrt())).clamp(-1.0, 1.0))
}

fn decode(blob: &[u8], dim: usize) -> Option<Vec<f32>> {
    if !(1..=2048).contains(&dim) || blob.len() != dim * 4 {
        return None;
    }
    let mut vector: Vec<f32> = blob
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let norm = vector
        .iter()
        .map(|&x| f64::from(x).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return None;
    }
    for x in &mut vector {
        *x = (f64::from(*x) / norm) as f32;
    }
    Some(vector)
}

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

pub(super) async fn apply(
    db: &mut SqliteConnection,
    candidates: &mut [Candidate],
    references: &[String],
) -> Result<(), AuthFailure> {
    if references.is_empty() || candidates.is_empty() {
        return Ok(());
    }
    // The registry has no active-manifest pointer yet. Stable order is a
    // deliberate provisional policy; never combine vector spaces.
    let models: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT id, version, dim FROM embedding_models
         WHERE status = 'allowed' ORDER BY id, version",
    )
    .fetch_all(&mut *db)
    .await?;
    for (model, version, dim) in models {
        let dim = dim as usize;
        if !(1..=2048).contains(&dim) {
            continue;
        }
        let mut sum = vec![0.0_f64; dim];
        for ids in references.chunks(EMBEDDING_BLOCK) {
            let mut vectors = load_block(db, ids, &model, &version, dim).await?;
            // Stable summation order independent of HashMap iteration.
            for id in ids {
                if let Some(vector) = vectors.remove(id) {
                    for (total, x) in sum.iter_mut().zip(vector) {
                        *total += f64::from(x);
                    }
                }
            }
        }
        let reference: Vec<f32> = sum.into_iter().map(|x| x as f32).collect();
        if cosine(&reference, &reference).is_none() {
            continue;
        }
        for block in candidates.chunks_mut(EMBEDDING_BLOCK) {
            let ids: Vec<String> = block
                .iter()
                .filter(|c| c.embedding_cosine.is_none())
                .map(|c| c.id.clone())
                .collect();
            let mut vectors = load_block(db, &ids, &model, &version, dim).await?;
            for candidate in block {
                let Some(vector) = vectors.remove(&candidate.id) else {
                    continue;
                };
                let Some(value) = cosine(&vector, &reference) else {
                    continue;
                };
                candidate.embedding_cosine = Some(value);
                candidate.embedding_version = Some((model.clone(), version.clone()));
                candidate.scoring_source = ScoringSource::Embedding {
                    model_id: model.clone(),
                    version: version.clone(),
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

pub(super) async fn nearest_to_recording(
    db: &mut SqliteConnection,
    recording: &str,
) -> Result<Vec<String>, AuthFailure> {
    let seed: Option<(String, String, i64, Vec<u8>)> = sqlx::query_as(
        "SELECT e.model_id, e.version, e.dim, e.vector FROM embeddings e
         JOIN embedding_models m ON m.id = e.model_id AND m.version = e.version
         WHERE e.recording_id = ? AND e.trust = 1 AND m.status = 'allowed' AND e.dim = m.dim
         ORDER BY e.model_id, e.version LIMIT 1",
    )
    .bind(recording)
    .fetch_optional(&mut *db)
    .await?;
    let Some((model, version, dim, blob)) = seed else {
        return Ok(Vec::new());
    };
    let Some(reference) = decode(&blob, dim as usize) else {
        return Ok(Vec::new());
    };
    let mut neighbors = Vec::<(f64, String)>::new();
    let mut after = String::new();
    // Bound SQLite and cosine work on the request path even as the catalog grows.
    for _ in 0..8 {
        let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
            "SELECT e.recording_id, e.vector FROM embeddings e
             JOIN recordings r ON r.id = e.recording_id AND r.merged_to IS NULL
             WHERE e.model_id = ? AND e.version = ? AND e.dim = ? AND e.trust = 1
               AND e.recording_id > ? AND e.recording_id <> ?
             ORDER BY e.recording_id LIMIT ?",
        )
        .bind(&model)
        .bind(&version)
        .bind(dim)
        .bind(&after)
        .bind(recording)
        .bind(EMBEDDING_BLOCK as i64)
        .fetch_all(&mut *db)
        .await?;
        let Some((last, _)) = rows.last() else {
            break;
        };
        after.clone_from(last);
        for (id, blob) in rows {
            if let Some(value) =
                decode(&blob, dim as usize).and_then(|vector| cosine(&reference, &vector))
            {
                if value > 0.0 {
                    neighbors.push((value, id));
                }
            }
        }
        neighbors.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(x.cmp(y)));
        neighbors.truncate(200);
    }
    Ok(neighbors.into_iter().map(|(_, id)| id).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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
