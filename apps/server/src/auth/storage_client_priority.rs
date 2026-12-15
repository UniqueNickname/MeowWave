//! A live device gets the first chance to supply its registered local copy.
use sqlx::{Sqlite, Transaction};

use super::login::AuthFailure;

pub(super) fn valid_media(digest: &str, size: i64, duration: i64) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && size > 0
        && ((1..=1_205_000).contains(&duration) || (duration == 0 && size <= 8 * 1024 * 1024))
}

pub(super) async fn expected(
    tx: &mut Transaction<'_, Sqlite>,
    job: &str,
    fence: i64,
    digest: &str,
    size: i64,
) -> Result<Option<i64>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT duration_ms FROM storage_client_upload_leases
         WHERE job_id=? AND fence=? AND digest=? AND size_bytes=?",
    )
    .bind(job)
    .bind(fence)
    .bind(digest)
    .bind(size)
    .fetch_optional(&mut **tx)
    .await?)
}

pub(super) async fn observe(
    tx: &mut Transaction<'_, Sqlite>,
    device: &str,
    now: i64,
    unavailable: Option<&str>,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO storage_client_upload_presence VALUES (?,?)
         ON CONFLICT(device_id) DO UPDATE SET last_seen=excluded.last_seen",
    )
    .bind(device)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM storage_client_upload_skips WHERE until_ms<=?")
        .bind(now)
        .execute(&mut **tx)
        .await?;
    if let Some(job) = unavailable {
        sqlx::query(
            "INSERT INTO storage_client_upload_skips (job_id,device_id,until_ms)
             SELECT id,?2,?3 FROM storage_jobs WHERE id=?1
             ON CONFLICT(job_id,device_id) DO UPDATE SET until_ms=excluded.until_ms",
        )
        .bind(job)
        .bind(device)
        .bind(now + 300_000)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
