use super::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Operation {
    Renew,
    Complete,
    Fail,
    Release,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    fence: i64,
    vector: Option<Vec<f64>>,
}

#[derive(sqlx::FromRow)]
struct Lease {
    recording: String,
    model_id: String,
    model_version: String,
    artifact_digest: String,
    file_digest: String,
    outcome: String,
    result_digest: Option<String>,
    status: String,
    until: Option<i64>,
}

pub(super) async fn update(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Operation)>, PathRejection>,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path((id, operation)) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let vector = match (operation, input.vector) {
        (Operation::Complete, Some(values))
            if (1..=2048).contains(&values.len()) && values.iter().all(|v| v.is_finite()) =>
        {
            Some(embeddings::normalized_vector(&values).ok_or(AuthFailure::Validation)?)
        }
        (Operation::Renew | Operation::Fail | Operation::Release, None) => None,
        _ => return Err(AuthFailure::Validation),
    };
    if input.fence < 1 {
        return Err(AuthFailure::Validation);
    }
    let id = id.to_string();
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = trusted(&mut tx, &headers).await?;
    let lease: Lease = sqlx::query_as(
        "SELECT j.scope AS recording, l.model_id, l.model_version, l.artifact_digest, l.file_digest,
                l.outcome, l.result_digest, j.status, j.lease_until AS until
         FROM jobs j JOIN embedding_analysis_leases l ON l.job_id = j.id
         WHERE j.kind = 'embedding_analysis' AND j.id = ?
           AND j.fence = ? AND l.fence = j.fence AND l.user_id = ? AND l.device_id = ?",
    )
    .bind(&id).bind(input.fence).bind(&account.user_id).bind(&account.device_id)
    .fetch_optional(&mut *tx).await?.ok_or(AuthFailure::SyncConflict)?;

    let digest = vector.as_ref().map(|bytes| embeddings::sha256_hex(bytes));
    let requested = match operation {
        Operation::Renew => "leased",
        Operation::Complete => "complete",
        Operation::Fail => "failed",
        Operation::Release => "released",
    };
    let body = if lease.outcome != "leased" {
        if lease.outcome != requested || lease.result_digest != digest {
            return Err(AuthFailure::SyncConflict);
        }
        json!({ "state": requested })
    } else {
        let now = now_ms().ok_or(AuthFailure::Unavailable)?;
        if lease.status != "running" || lease.until.is_none_or(|until| until <= now) {
            return Err(AuthFailure::SyncConflict);
        }
        if matches!(operation, Operation::Renew | Operation::Complete) {
            let model = active_model(&mut tx)
                .await?
                .filter(|m| {
                    m.id == lease.model_id
                        && m.version == lease.model_version
                        && m.artifact_digest == lease.artifact_digest
                })
                .ok_or(AuthFailure::EmbeddingModelNotAdmitted)?;
            let canonical: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ? AND merged_to IS NULL)",
            )
            .bind(&lease.recording)
            .fetch_one(&mut *tx)
            .await?;
            if !canonical || !ready(&mut tx, &account, &lease.recording).await? {
                return Err(AuthFailure::SyncConflict);
            }
            if let Some(vector) = &vector {
                if model.dim as usize * 4 != vector.len() {
                    return Err(AuthFailure::Validation);
                }
                store(&mut tx, &lease, &account, vector, now).await?;
            }
        }
        if matches!(operation, Operation::Renew) {
            let until = now + LEASE_MS;
            sqlx::query("UPDATE jobs SET lease_until = ? WHERE id = ? AND fence = ?")
                .bind(until)
                .bind(&id)
                .bind(input.fence)
                .execute(&mut *tx)
                .await?;
            lease_json(&id, &lease.recording, input.fence, until)
        } else {
            let (status, next, error) = match operation {
                Operation::Complete => ("succeeded", now, None),
                Operation::Fail => ("retry", now + 15 * 60_000, Some("CLIENT_ANALYSIS_FAILED")),
                Operation::Release => ("queued", now, None),
                Operation::Renew => unreachable!(),
            };
            sqlx::query(
                "UPDATE jobs SET status = ?1, lease_until = NULL, next_attempt_at = ?2,
                   succeeded_at = CASE WHEN ?1 = 'succeeded' THEN ?2 END, error_code = ?3
                 WHERE id = ?4 AND fence = ?5",
            )
            .bind(status)
            .bind(next)
            .bind(error)
            .bind(&id)
            .bind(input.fence)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE embedding_analysis_leases SET outcome = ?, result_digest = ? WHERE job_id = ?")
                .bind(requested).bind(digest).bind(&id).execute(&mut *tx).await?;
            json!({ "state": requested })
        }
    };
    tx.commit().await?;
    Ok(response(body))
}

async fn store(
    db: &mut SqliteConnection,
    lease: &Lease,
    account: &ActiveAccount,
    vector: &[u8],
    now: i64,
) -> Result<(), AuthFailure> {
    let provenance = json!({
        "kind": "windows_client",
        "artifact_digest": lease.artifact_digest,
        "file_digest": lease.file_digest,
    });
    sqlx::query(
        "INSERT INTO embeddings (recording_id, model_id, version, dim, vector, checksum, provenance, created_at, trust, updated_by)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?)
         ON CONFLICT(recording_id, model_id, version) DO UPDATE SET dim = excluded.dim, vector = excluded.vector,
            checksum = excluded.checksum, provenance = excluded.provenance, created_at = excluded.created_at,
            trust = excluded.trust, updated_by = excluded.updated_by
         WHERE embeddings.trust = 0",
    )
    .bind(&lease.recording).bind(&lease.model_id).bind(&lease.model_version)
    .bind((vector.len() / 4) as i64).bind(vector).bind(embeddings::sha256_hex(vector))
    .bind(provenance.to_string()).bind(now).bind(&account.user_id).execute(db).await?;
    Ok(())
}
