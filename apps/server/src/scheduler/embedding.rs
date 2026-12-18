// Versioned embedding jobs. No synthetic audio or vectors in production.
use sqlx::SqlitePool;
use uuid::Uuid;

#[cfg(test)]
use super::{clock, queue};
use crate::config::ServerConfig;

pub(crate) const EMBEDDING_JOB_KIND: &str = "embedding_analysis";

pub(crate) fn slot(model: &str, version: &str) -> String {
    format!("{}:{}:{}:{}", model.len(), model, version.len(), version)
}

pub(crate) fn job_id(recording: &str, slot: &str) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("{EMBEDDING_JOB_KIND}:{recording}:{slot}").as_bytes(),
    )
}

pub(super) async fn enqueue(
    database: &SqlitePool,
    config: &ServerConfig,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let recent: i64 =
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = ? AND scheduled_at > ?")
            .bind(EMBEDDING_JOB_KIND)
            .bind(now.saturating_sub(60_000))
            .fetch_one(&mut *tx)
            .await?;
    let budget = config
        .embedding_enqueue_rate_per_minute
        .saturating_sub(recent as u64);
    if budget == 0 {
        return tx.commit().await;
    }
    // Limit missing recording/model/version pairs, excluding already live jobs.
    let pairs: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT r.id, m.id, m.version FROM recordings r
         CROSS JOIN embedding_models m
         WHERE r.merged_to IS NULL AND m.status = 'allowed'
           AND (json_extract(m.manifest, '$.runtime') IS NOT 'onnxruntime' OR EXISTS (
               SELECT 1 FROM device_availability a
               JOIN embedding_analysis_trusted_devices trust
                 ON (trust.user_id, trust.device_id) = (a.user_id, a.device_id)
               JOIN devices d ON (d.user_id, d.id) = (a.user_id, a.device_id)
               JOIN users u ON u.id = a.user_id
               WHERE a.recording_id = r.id AND a.state = 'available' AND d.platform = 'windows'
                 AND d.revoked_at IS NULL AND u.status = 'active'
           ))
           AND NOT EXISTS (
               SELECT 1 FROM embeddings e
               WHERE e.recording_id = r.id AND e.model_id = m.id
                 AND e.version = m.version AND e.dim = m.dim
           )
           AND NOT EXISTS (
               SELECT 1 FROM jobs j WHERE j.kind = 'embedding_analysis'
                 AND j.scope = r.id AND j.slot =
                   length(CAST(m.id AS BLOB)) || ':' || m.id || ':' ||
                   length(CAST(m.version AS BLOB)) || ':' || m.version
                 AND j.status NOT IN ('succeeded', 'superseded')
           )
         ORDER BY r.id, m.id, m.version LIMIT ?",
    )
    .bind(i64::try_from(budget).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;
    for (recording, model, version) in pairs {
        let slot = slot(&model, &version);
        let id = job_id(&recording, &slot).to_string();
        sqlx::query(
            "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
             VALUES (?, ?, ?, ?, 'queued', ?, ?)
             ON CONFLICT (kind, scope, slot) DO UPDATE SET
               status = 'queued', scheduled_at = excluded.scheduled_at,
               next_attempt_at = excluded.next_attempt_at, attempt = 0,
               error_code = NULL, lease_until = NULL
             WHERE jobs.status IN ('succeeded', 'superseded')",
        )
        .bind(id)
        .bind(EMBEDDING_JOB_KIND)
        .bind(recording)
        .bind(slot)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

// An external contributor can supply a vector after enqueue. Reconcile only
// queued/retry jobs (or expired leases), never steal a living worker's lease.
pub(super) async fn reconcile_cached(database: &SqlitePool, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE jobs SET status = 'succeeded', succeeded_at = ?1,
           error_code = NULL, lease_until = NULL
         WHERE kind = 'embedding_analysis'
           AND (status IN ('queued', 'retry') OR
                (status = 'running' AND lease_until <= ?1))
           AND EXISTS (
             SELECT 1 FROM embeddings e JOIN embedding_models m
               ON m.id = e.model_id AND m.version = e.version
             WHERE e.recording_id = jobs.scope AND e.dim = m.dim
               AND m.status = 'allowed' AND jobs.slot =
                 length(CAST(m.id AS BLOB)) || ':' || m.id || ':' ||
                 length(CAST(m.version AS BLOB)) || ':' || m.version
           )",
    )
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

// Atomic admission: count only live leases and include the new claim in the
// configured cap. The real worker must use this rather than claim_global.
#[cfg(test)]
pub(super) async fn claim(
    database: &SqlitePool,
    config: &ServerConfig,
    now: i64,
) -> Result<Option<queue::Claimed>, sqlx::Error> {
    let cap = config.embedding_concurrent_analyses.min(2) as i64;
    sqlx::query_as(
        "UPDATE jobs SET status = 'running', fence = fence + 1,
           attempt = attempt + 1, last_started_at = ?1, lease_until = ?2
         WHERE id = (
           SELECT id FROM jobs WHERE kind = 'embedding_analysis'
             AND ((status IN ('queued', 'retry') AND next_attempt_at <= ?1)
                  OR (status = 'running' AND lease_until <= ?1))
             AND (SELECT count(*) FROM jobs WHERE kind = 'embedding_analysis'
                   AND status = 'running' AND lease_until > ?1) < ?3
           ORDER BY next_attempt_at, id LIMIT 1
         )
         RETURNING id, kind, scope, slot, fence, attempt, generation_revision, manual_priority",
    )
    .bind(now)
    .bind(now + 90_000)
    .bind(cap)
    .fetch_optional(database)
    .await
}

// Test-only execution harness. The real audio source/model adapter is not
// available yet. Its eventual implementation must enforce hard resource
// limits and renew the lease during analysis, outside a write transaction.
#[cfg(test)]
pub(super) async fn process(
    database: &SqlitePool,
    config: &ServerConfig,
    job: &queue::Claimed,
    analyzer: &dyn super::analyzer::AudioAnalyzer,
    audio: impl FnOnce() -> Vec<u8>,
) -> Result<(), sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    if !queue::owns_lease(&mut tx, job, now).await? {
        return tx.commit().await;
    }
    let model: Option<(String, String, i64)> = sqlx::query_as(
        "SELECT id, version, dim FROM embedding_models
         WHERE status = 'allowed' AND
           length(CAST(id AS BLOB)) || ':' || id || ':' ||
           length(CAST(version AS BLOB)) || ':' || version = ?",
    )
    .bind(&job.slot)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((model, version, dim)) = model else {
        return Err(sqlx::Error::Protocol("No admitted model".into()));
    };
    let cached: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embeddings WHERE recording_id = ?
         AND model_id = ? AND version = ? AND dim = ?)",
    )
    .bind(&job.scope)
    .bind(&model)
    .bind(&version)
    .bind(dim)
    .fetch_one(&mut *tx)
    .await?;
    if cached {
        queue::complete(&mut tx, job, now).await?;
        return tx.commit().await;
    }
    tx.commit().await?;

    let start = std::time::Instant::now();
    let audio = audio();
    super::analyzer::check_memory_limit(&audio, config.embedding_memory_bytes)
        .map_err(|_| sqlx::Error::Protocol("Memory limit exceeded".into()))?;
    let bytes = analyzer
        .analyze(&audio, dim as usize)
        .map_err(|_| sqlx::Error::Protocol("Analysis failed".into()))?;
    drop(audio);
    if start.elapsed().as_millis() > u128::from(config.embedding_cpu_time_ms) {
        return Err(sqlx::Error::Protocol("Analysis deadline exceeded".into()));
    }
    let norm: f64 = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            let x = f64::from(f32::from_le_bytes(*b));
            x * x
        })
        .sum();
    if bytes.len() != dim as usize * 4 || !norm.is_finite() || (norm - 1.0).abs() > 1e-5 {
        return Err(sqlx::Error::Protocol("Invalid vector".into()));
    }
    // Fresh clock and model admission under the publication transaction.
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    if !queue::owns_lease(&mut tx, job, now).await? {
        return tx.commit().await;
    }
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embedding_models WHERE id = ? AND version = ?
          AND dim = ? AND status = 'allowed') AND
         EXISTS(SELECT 1 FROM recordings WHERE id = ? AND merged_to IS NULL)",
    )
    .bind(&model)
    .bind(&version)
    .bind(dim)
    .bind(&job.scope)
    .fetch_one(&mut *tx)
    .await?;
    if !valid {
        return Err(sqlx::Error::Protocol("Model or recording changed".into()));
    }
    use sha2::{Digest, Sha256};
    let checksum: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector,
           checksum, provenance, created_at, trust, updated_by)
         VALUES (?, ?, ?, ?, ?, ?, 'test-only analysis', ?, 0, NULL)
         ON CONFLICT (recording_id, model_id, version) DO NOTHING",
    )
    .bind(&job.scope)
    .bind(model)
    .bind(version)
    .bind(dim)
    .bind(bytes)
    .bind(checksum)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    queue::complete(&mut tx, job, now).await?;
    tx.commit().await
}
