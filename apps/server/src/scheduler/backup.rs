// Снимки БД (ADMIN.md): исполнитель создаёт файл снимка, проверяет его целостность
// и под защитой fence пишет итог в jobs и в строку backups.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection, SqlitePool};
use tokio::io::AsyncReadExt;

use super::{clock, queue, queue::Claimed};

pub(crate) const BACKUP_JOB_KIND: &str = "backup_create";
pub(super) const BACKUP_ERROR: &str = "BACKUP_CREATE_FAILED";

// После четвёртой попытки снимок закрывается как failed: админ видит итог
// и создаёт новый, бесконечный backoff для бэкапов не предусмотрен.
pub(super) const MAX_ATTEMPTS: i64 = 4;

// Путь снимка в серверном корне: каталог backups рядом с файлом основной БД,
// имя выводится из id снимка (ADMIN.md: путь выводится политикой сервера).
async fn backup_file(
    connection: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    backup_id: &str,
) -> Result<PathBuf, sqlx::Error> {
    let database_file: String =
        sqlx::query_scalar("SELECT file FROM pragma_database_list WHERE name = 'main'")
            .fetch_one(&mut **connection)
            .await?;
    Ok(Path::new(&database_file)
        .parent()
        .unwrap_or(Path::new("."))
        .join("backups")
        .join(format!("{backup_id}.sqlite")))
}

// Снимок БД: VACUUM INTO в файл снимка, проверка quick_check/foreign_key_check
// внутри файла и digest для будущего preview. Итог пишется под защитой fence.
pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }
    let queued: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM backups WHERE id = ?1 AND state = 'queued')",
    )
    .bind(&job.slot)
    .fetch_one(&mut *transaction)
    .await?;
    if !queued {
        return transaction.commit().await;
    }
    let target = backup_file(&mut transaction, &job.slot).await?;

    // Файл может остаться от прерванной попытки — VACUUM INTO не перезаписывает.
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
    }
    let _ = fs::remove_file(&target);
    let target_text = target.to_string_lossy().to_string();
    transaction.commit().await?;

    sqlx::query("VACUUM INTO ?")
        .bind(&target_text)
        .execute(database)
        .await?;

    // Проверка выполняется уже в файле снимка, отдельным соединением.
    let options = SqliteConnectOptions::new()
        .filename(&target)
        .create_if_missing(false)
        .read_only(true);
    let mut connection = SqliteConnection::connect_with(&options).await?;
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_all(&mut connection)
        .await?;
    let foreign_violations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
            .fetch_one(&mut connection)
            .await?;
    connection.close().await?;
    if checks.len() != 1 || checks[0] != "ok" || foreign_violations != 0 {
        let _ = fs::remove_file(&target);
        return Err(sqlx::Error::Protocol(
            "Backup integrity check failed".into(),
        ));
    }

    // Bound memory and let shutdown interrupt the digest between file reads.
    let (sha256, size_bytes) = digest_snapshot(&target).await.map_err(sqlx::Error::Io)?;

    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if owns_lease {
        sqlx::query(
            "UPDATE backups SET state = 'ready', size_bytes = ?2, sha256 = ?3, completed_at = ?4
             WHERE id = ?1 AND state = 'queued'",
        )
        .bind(&job.slot)
        .bind(size_bytes)
        .bind(&sha256)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        queue::complete(&mut transaction, job, now).await?;
    }
    transaction.commit().await
}

async fn digest_snapshot(path: &Path) -> io::Result<(String, i64)> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut digest = Sha256::new();
    let mut size = 0i64;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = match file.read(&mut buffer).await {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
        size = size.saturating_add(count as i64);
    }
    let sha256 = digest
        .finalize()
        .iter()
        .fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        });
    Ok((sha256, size))
}

// Исчерпанные попытки снимка: задача и строка backups закрываются вместе.
pub(super) async fn fail(
    database: &SqlitePool,
    job: &Claimed,
    now: i64,
) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "UPDATE jobs SET status = 'failed', error_code = 'BACKUP_CREATE_FAILED', lease_until = NULL
         WHERE id = ?1 AND fence = ?2 AND status = 'running' AND lease_until > ?3",
    )
    .bind(&job.id)
    .bind(job.fence)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    // Обновление привязано к задаче, чтобы не пометить failed чужой снимок.
    sqlx::query(
        "UPDATE backups SET state = 'failed', error_code = 'BACKUP_CREATE_FAILED', completed_at = ?3
         WHERE id = ?1 AND state = 'queued'
           AND EXISTS (SELECT 1 FROM jobs WHERE id = ?2 AND status = 'failed')",
    )
    .bind(&job.slot)
    .bind(&job.id)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await
}
