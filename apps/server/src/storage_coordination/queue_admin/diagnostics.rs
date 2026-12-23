//! Bounded, owner-only diagnostics from existing fenced job evidence.
//! No credentials, file paths, external keys, or device/user identifiers.
use std::collections::HashMap;

use serde::Serialize;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::JobRow;

#[derive(Default, Serialize)]
pub(super) struct Diagnostics {
    local_state: String,
    local_reason: Option<String>,
    known_sources: Vec<String>,
    source_attempts: Vec<SourceAttempt>,
}

#[derive(Serialize, sqlx::FromRow)]
struct SourceAttempt {
    #[serde(skip)]
    operation_key: String,
    provider: String,
    outcome: String,
    elapsed_ms: i64,
}

#[derive(sqlx::FromRow)]
struct Evidence {
    job_id: String,
    local_state: String,
    local_reason: Option<String>,
    sources: Option<String>,
}

pub(super) async fn attach(
    db: &mut SqliteConnection,
    jobs: &mut [JobRow],
    now: i64,
) -> Result<(), sqlx::Error> {
    let ids = serde_json::json!(jobs.iter().map(|job| &job.id).collect::<Vec<_>>()).to_string();
    // Walk aliases in the same direction as fallback eligibility, but do not
    // expose the supplying users/devices. Presence indicates a polling client,
    // not a guarantee that the file can be opened or transmitted.
    let rows: Vec<Evidence> = sqlx::query_as(
        "WITH RECURSIVE selected AS (
            SELECT j.* FROM storage_jobs j JOIN json_each(?1) ids ON ids.value=j.id
         ), linked(job_id,recording_id) AS (
            SELECT id,recording_id FROM selected WHERE recording_id IS NOT NULL
            UNION SELECT j.id,t.recording_id FROM selected j JOIN release_tracks t ON t.release_id=j.release_id
            UNION SELECT l.job_id,r.id FROM linked l JOIN recordings r ON r.merged_to=l.recording_id
         ), offers(job_id,device_id) AS (
            SELECT l.job_id,d.device_id FROM linked l JOIN device_availability d
                ON d.recording_id=l.recording_id AND d.state='available'
            JOIN devices dv ON dv.id=d.device_id AND dv.revoked_at IS NULL
            JOIN users u ON u.id=d.user_id AND u.status='active'
            JOIN selected j ON j.id=l.job_id
            WHERE j.kind='artwork' OR (j.quality_profile='original' AND NOT EXISTS (
                SELECT 1 FROM storage_local_import_targets t WHERE t.recording_id=j.recording_id))
            UNION SELECT j.id,t.device_id FROM selected j JOIN storage_local_import_targets t
                ON t.recording_id=j.recording_id
            JOIN devices dv ON dv.id=t.device_id AND dv.revoked_at IS NULL
            JOIN users u ON u.id=t.user_id AND u.status='active'
            WHERE j.kind IN ('resolve','audio') AND
                (j.quality_profile='original' OR j.quality_profile='upgrade:'||t.digest)
         )
         SELECT j.id AS job_id,
            CASE
              WHEN EXISTS(SELECT 1 FROM storage_client_upload_leases f
                          WHERE f.job_id=j.id AND f.fence=j.fence) THEN
                  CASE j.status WHEN 'completed' THEN 'transferred'
                    WHEN 'running' THEN 'transferring' ELSE 'transfer_failed' END
              WHEN EXISTS(SELECT 1 FROM offers o JOIN storage_client_upload_presence p
                         ON p.device_id=o.device_id AND p.last_seen>?2-60000
                         WHERE o.job_id=j.id AND NOT EXISTS (
                           SELECT 1 FROM storage_client_upload_skips s
                           WHERE s.job_id=j.id AND s.device_id=o.device_id AND s.until_ms>?2))
                THEN 'client_online'
              WHEN EXISTS(SELECT 1 FROM offers o JOIN storage_client_upload_skips s
                           ON s.job_id=o.job_id AND s.device_id=o.device_id AND s.until_ms>?2
                           WHERE o.job_id=j.id) THEN 'client_deferred'
              WHEN EXISTS(SELECT 1 FROM offers o WHERE o.job_id=j.id) THEN 'client_offline'
              ELSE 'no_reported_copy'
            END AS local_state,
            (SELECT s.reason FROM storage_client_upload_skips s JOIN offers o
              ON o.job_id=s.job_id AND o.device_id=s.device_id WHERE s.job_id=j.id
              AND s.diagnostic_until_ms>?2 AND s.reason IS NOT NULL
              ORDER BY s.diagnostic_until_ms DESC LIMIT 1) AS local_reason,
            (SELECT group_concat(DISTINCT s.provider) FROM linked l JOIN recording_sources s
              ON s.recording_id=l.recording_id WHERE l.job_id=j.id AND j.recording_id IS NOT NULL)
              AS sources
         FROM selected j",
    )
    .bind(ids)
    .bind(now)
    .fetch_all(&mut *db)
    .await?;
    let mut evidence: HashMap<_, _> = rows
        .into_iter()
        .map(|row| (row.job_id.clone(), row))
        .collect();
    let keys: HashMap<_, _> = jobs
        .iter()
        .map(|job| {
            (
                job.id.clone(),
                Uuid::new_v5(
                    &Uuid::NAMESPACE_OID,
                    format!("{}:{}", job.id, job.fence).as_bytes(),
                )
                .to_string(),
            )
        })
        .collect();
    let operations = serde_json::json!(keys.values().collect::<Vec<_>>()).to_string();
    let samples: Vec<SourceAttempt> = sqlx::query_as(
        "SELECT operation_key,provider,outcome,elapsed_ms FROM storage_source_samples
         WHERE operation_key IN (SELECT value FROM json_each(?1))
         ORDER BY provider",
    )
    .bind(operations)
    .fetch_all(db)
    .await?;
    let mut by_key: HashMap<String, Vec<SourceAttempt>> = HashMap::new();
    for sample in samples {
        by_key
            .entry(sample.operation_key.clone())
            .or_default()
            .push(sample);
    }
    for job in jobs {
        if let Some(row) = evidence.remove(&job.id) {
            let mut known_sources: Vec<_> = row
                .sources
                .as_deref()
                .unwrap_or_default()
                .split(',')
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            known_sources.sort();
            job.diagnostics = Some(Diagnostics {
                local_state: row.local_state,
                local_reason: row.local_reason,
                known_sources,
                source_attempts: keys
                    .get(&job.id)
                    .and_then(|key| by_key.remove(key))
                    .unwrap_or_default(),
            });
        }
    }
    Ok(())
}
