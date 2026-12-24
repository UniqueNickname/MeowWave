//! Private, profile-local durable state for explicitly confirmed imports.
use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

use super::Error;

pub(crate) struct Seed {
    pub(crate) ordinal: i64,
    pub(crate) recording_id: Uuid,
    pub(crate) path: Vec<u8>,
    pub(crate) root: Vec<u8>,
    pub(crate) size: i64,
    pub(crate) digest: Vec<u8>,
    pub(crate) duration: i64,
    pub(crate) origin: Option<String>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct Work {
    pub(crate) job_id: String,
    pub(crate) file_key: String,
    pub(crate) recording_id: String,
    pub(crate) source_path: Vec<u8>,
    pub(crate) selection_root: Vec<u8>,
    pub(crate) size_bytes: i64,
    pub(crate) sha256: Vec<u8>,
    pub(crate) duration_ms: i64,
    pub(crate) declared_origin: Option<String>,
    pub(crate) attempts: i64,
    pub(crate) offer_to_storage: bool,
}

#[derive(sqlx::FromRow, Serialize)]
pub(crate) struct Status {
    pub(crate) id: String,
    scan_id: String,
    scan_total: Option<i64>,
    revision: i64,
    state: String,
    offer_to_storage: bool,
    total: i64,
    total_bytes: i64,
    imported: i64,
    imported_bytes: i64,
    failed: i64,
    canceled: i64,
    stage: Option<String>,
    last_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Pause,
    Resume,
    Cancel,
    Retry,
}

fn unavailable(_: sqlx::Error) -> Error {
    Error::Unavailable
}

pub(crate) async fn enqueue(
    db: &mut SqliteConnection,
    device: Uuid,
    scan: Uuid,
    revision: u32,
    offer_to_storage: bool,
    scan_total: usize,
    rows: Vec<Seed>,
) -> Result<String, Error> {
    if rows.is_empty() || rows.len() > scan_total || scan_total > 25_000 {
        return Err(Error::Invalid);
    }
    let id = Uuid::new_v4().to_string();
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let inserted = sqlx::query(
        "INSERT INTO local_audio_import_jobs(id,device_id,scan_id,scan_revision,offer_to_storage,scan_total)
         VALUES(?,?,?,?,?,?) ON CONFLICT(device_id,scan_id,scan_revision) DO NOTHING",
    )
    .bind(&id)
    .bind(device.to_string())
    .bind(scan.to_string())
    .bind(i64::from(revision))
    .bind(offer_to_storage)
    .bind(scan_total as i64)
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    if inserted.rows_affected() == 0 {
        let existing = sqlx::query_scalar(
            "SELECT id FROM local_audio_import_jobs WHERE device_id=? AND scan_id=? AND scan_revision=?",
        )
        .bind(device.to_string())
        .bind(scan.to_string())
        .bind(i64::from(revision))
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        return Ok(existing);
    }

    for row in rows {
        let mut key = row.recording_id.to_string();
        use std::fmt::Write as _;
        for b in &row.digest {
            write!(key, "{b:02x}").map_err(|_| Error::Invalid)?;
        }
        sqlx::query(
            "INSERT INTO local_audio_import_files
             (job_id,file_key,ordinal,recording_id,source_path,selection_root,
              size_bytes,sha256,duration_ms,declared_origin)
             VALUES(?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(key)
        .bind(row.ordinal)
        .bind(row.recording_id.to_string())
        .bind(row.path)
        .bind(row.root)
        .bind(row.size)
        .bind(row.digest)
        .bind(row.duration)
        .bind(row.origin)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(id)
}

pub(crate) async fn status(
    db: &mut SqliteConnection,
    device: Uuid,
    id: Option<&str>,
) -> Result<Option<Status>, Error> {
    sqlx::query_as(
        "SELECT j.id,j.scan_id,j.scan_total,j.revision,j.state,j.offer_to_storage,COUNT(*) AS total,
                SUM(f.size_bytes) AS total_bytes,SUM(f.state='done') AS imported,
                SUM(f.bytes_committed) AS imported_bytes,SUM(f.state='failed') AS failed,
                SUM(f.state='canceled') AS canceled,
                MAX(CASE WHEN f.state IN ('preparing','copying','committing') THEN f.state END) AS stage,
                MAX(f.error) AS last_error
         FROM local_audio_import_jobs j JOIN local_audio_import_files f ON f.job_id=j.id
         WHERE j.device_id=?1 AND (?2 IS NULL OR j.id=?2)
         GROUP BY j.id ORDER BY j.created_at DESC,j.rowid DESC LIMIT 1",
    )
    .bind(device.to_string())
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(unavailable)
}

pub(crate) async fn control(
    db: &mut SqliteConnection,
    device: Uuid,
    id: Uuid,
    revision: i64,
    action: Action,
) -> Result<(), Error> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let (target, requested) = match action {
        Action::Pause => ("paused", "pause"),
        Action::Resume => ("queued", "resume"),
        Action::Cancel => ("canceled", "cancel"),
        Action::Retry => ("queued", "retry"),
    };
    let result = sqlx::query(
        "UPDATE local_audio_import_jobs SET state=?1,revision=revision+1
         WHERE id=?3 AND device_id=?4 AND revision=?5 AND
         CASE ?2 WHEN 'pause' THEN state IN ('queued','active')
                 WHEN 'resume' THEN state='paused'
                 WHEN 'cancel' THEN state IN ('queued','active','paused')
                 WHEN 'retry' THEN state IN ('finished','canceled') AND EXISTS(
                     SELECT 1 FROM local_audio_import_files
                     WHERE job_id=?3 AND state IN ('failed','canceled'))
                 ELSE 0 END",
    )
    .bind(target)
    .bind(requested)
    .bind(id.to_string())
    .bind(device.to_string())
    .bind(revision)
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    if result.rows_affected() != 1 {
        return Err(Error::Conflict);
    }
    if matches!(action, Action::Cancel | Action::Retry) {
        let sql = match action {
            Action::Cancel => {
                "UPDATE local_audio_import_files SET state='canceled',error=NULL
                WHERE job_id=? AND state='pending'"
            }
            _ => {
                "UPDATE local_audio_import_files SET state='pending',error=NULL
                WHERE job_id=? AND state IN ('failed','canceled')"
            }
        };
        sqlx::query(sql)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
    }
    tx.commit().await.map_err(unavailable)
}

pub(crate) async fn needs_processing(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<bool, Error> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM local_audio_import_jobs j WHERE j.device_id=?
          AND (j.state IN ('queued','active') OR EXISTS(
            SELECT 1 FROM local_audio_import_files f WHERE f.job_id=j.id AND (f.staging_id IS NOT NULL OR f.pending_file_id IS NOT NULL))))",
    )
    .bind(device.to_string()).fetch_one(db).await.map_err(unavailable)
}

// A token is persisted before its private staging directory is created.
pub(crate) async fn journal_stage(
    db: &mut SqliteConnection,
    work: &Work,
    token: Uuid,
) -> Result<bool, Error> {
    let saved = sqlx::query(
        "UPDATE local_audio_import_files SET staging_id=?
        WHERE job_id=? AND file_key=? AND attempts=? AND state='copying'",
    )
    .bind(token.to_string())
    .bind(&work.job_id)
    .bind(&work.file_key)
    .bind(work.attempts)
    .execute(db)
    .await
    .map_err(unavailable)?;
    Ok(saved.rows_affected() == 1)
}

pub(crate) async fn staged_tokens(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<Vec<String>, Error> {
    sqlx::query_scalar(
        "SELECT f.staging_id FROM local_audio_import_files f JOIN local_audio_import_jobs j ON j.id=f.job_id
         WHERE j.device_id=? AND f.staging_id IS NOT NULL ORDER BY j.created_at LIMIT 128",
    ).bind(device.to_string()).fetch_all(db).await.map_err(unavailable)
}

pub(crate) async fn forget_stage(
    db: &mut SqliteConnection,
    device: Uuid,
    token: Uuid,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE local_audio_import_files SET staging_id=NULL WHERE staging_id=?
        AND job_id IN (SELECT id FROM local_audio_import_jobs WHERE device_id=?)",
    )
    .bind(token.to_string())
    .bind(device.to_string())
    .execute(db)
    .await
    .map_err(unavailable)?;
    Ok(())
}

pub(crate) async fn recover(db: &mut SqliteConnection, device: Uuid) -> Result<(), Error> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    sqlx::query(
        "UPDATE local_audio_import_files AS f
         SET state=CASE WHEN j.state='canceled' THEN 'canceled' ELSE 'pending' END
         FROM local_audio_import_jobs j WHERE j.id=f.job_id AND j.device_id=?
         AND f.state IN ('preparing','copying','committing')",
    )
    .bind(device.to_string())
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    sqlx::query(
        "UPDATE local_audio_import_jobs AS j SET state='finished',revision=revision+1
         WHERE j.device_id=? AND j.state IN ('active','paused')
         AND NOT EXISTS(SELECT 1 FROM local_audio_import_files f WHERE f.job_id=j.id
             AND f.state IN ('pending','preparing','copying','committing'))",
    )
    .bind(device.to_string())
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)
}

pub(crate) async fn claim(db: &mut SqliteConnection, device: Uuid) -> Result<Option<Work>, Error> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let work: Option<Work> = sqlx::query_as(
        "UPDATE local_audio_import_files SET state='preparing',attempts=attempts+1
         WHERE (job_id,file_key) IN (
           SELECT f.job_id,f.file_key FROM local_audio_import_files f
           JOIN local_audio_import_jobs j ON j.id=f.job_id
           WHERE j.device_id=?1 AND j.state IN ('queued','active') AND f.state='pending'
           AND NOT EXISTS (
              SELECT 1 FROM local_audio_import_files running
              JOIN local_audio_import_jobs owner ON owner.id=running.job_id
              WHERE owner.device_id=?1 AND running.state IN ('preparing','copying','committing'))
           ORDER BY j.created_at,j.rowid,f.ordinal LIMIT 1
         )
         RETURNING job_id,file_key,recording_id,source_path,selection_root,size_bytes,sha256,
                   duration_ms,declared_origin,attempts,
                   (SELECT offer_to_storage FROM local_audio_import_jobs WHERE id=job_id) AS offer_to_storage",
    )
    .bind(device.to_string())
    .fetch_optional(&mut *tx)
    .await
    .map_err(unavailable)?;
    if let Some(file) = &work {
        sqlx::query("UPDATE local_audio_import_jobs SET state='active',revision=revision+1 WHERE id=? AND state='queued'")
            .bind(&file.job_id)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
    }
    tx.commit().await.map_err(unavailable)?;
    Ok(work)
}

pub(crate) async fn advance(
    db: &mut SqliteConnection,
    work: &Work,
    stage: &str,
) -> Result<bool, Error> {
    let prior = match stage {
        "copying" => "preparing",
        "committing" => "copying",
        _ => return Err(Error::Invalid),
    };
    let result = sqlx::query(
        "UPDATE local_audio_import_files SET state=? WHERE job_id=? AND file_key=? AND attempts=? AND state=?
         AND EXISTS(SELECT 1 FROM local_audio_import_jobs WHERE id=? AND state='active')",
    )
    .bind(stage).bind(&work.job_id).bind(&work.file_key).bind(work.attempts).bind(prior).bind(&work.job_id)
    .execute(db).await.map_err(unavailable)?;
    Ok(result.rows_affected() == 1)
}

pub(crate) async fn finish(
    db: &mut SqliteConnection,
    work: &Work,
    result: Result<Option<&str>, &str>,
) -> Result<(), Error> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let (done, error) = match result {
        Ok(asset) => (asset, None),
        Err(error) => (None, Some(error)),
    };
    let result = sqlx::query(
        "UPDATE local_audio_import_files
         SET state=CASE WHEN ?1 IS NOT NULL THEN 'done'
                        WHEN (SELECT state FROM local_audio_import_jobs WHERE id=?3)='canceled' THEN 'canceled'
                        WHEN ?2 IS NOT NULL THEN 'failed' ELSE 'pending' END,
             asset_id=?1,error=?2,bytes_committed=CASE WHEN ?1 IS NULL THEN 0 ELSE size_bytes END
         WHERE job_id=?3 AND file_key=?4 AND attempts=?5 AND state IN ('preparing','copying','committing')",
    )
    .bind(done).bind(error).bind(&work.job_id).bind(&work.file_key).bind(work.attempts)
    .execute(&mut *tx).await.map_err(unavailable)?;
    if result.rows_affected() != 1 {
        // Bulk-managed publication also finalizes the row in the same SQLite
        // transaction, so a crash cannot leave a published file unfinished.
        let already_done: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM local_audio_import_files WHERE job_id=? AND file_key=?
                            AND attempts=? AND state='done' AND asset_id=?)",
        )
        .bind(&work.job_id)
        .bind(&work.file_key)
        .bind(work.attempts)
        .bind(done)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if !already_done {
            return Err(Error::Conflict);
        }
    }
    sqlx::query(
        "UPDATE local_audio_import_jobs SET state='finished',revision=revision+1 WHERE id=?1
         AND state IN ('queued','active','paused')
         AND NOT EXISTS(SELECT 1 FROM local_audio_import_files WHERE job_id=?1
             AND state IN ('pending','preparing','copying','committing'))",
    )
    .bind(&work.job_id)
    .execute(&mut *tx)
    .await
    .map_err(unavailable)?;
    tx.commit().await.map_err(unavailable)
}

#[cfg(test)]
mod tests;
