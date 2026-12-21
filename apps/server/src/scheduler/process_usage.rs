//! Optional, process-scoped resources. Never estimate a job's isolated cost
//! from this process sample: unrelated requests and workers can overlap it.
use sqlx::SqlitePool;

use super::queue::Claimed;

pub(super) struct Sample {
    cpu_us: i128,
    peak_rss_bytes: i64,
}

#[cfg(target_os = "linux")]
pub(super) fn sample() -> Option<Sample> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // SAFETY: getrusage writes a libc::rusage to this live, aligned output
    // pointer. The result is initialized only when the call returns success.
    let usage = unsafe {
        if libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) != 0 {
            return None;
        }
        usage.assume_init()
    };
    let micros = |tv: libc::timeval| i128::from(tv.tv_sec) * 1_000_000 + i128::from(tv.tv_usec);
    // On Linux ru_maxrss is expressed in KiB, not bytes.
    let peak_rss_bytes = i64::try_from(i128::from(usage.ru_maxrss) * 1_024).ok()?;
    (peak_rss_bytes > 0).then_some(Sample {
        cpu_us: micros(usage.ru_utime) + micros(usage.ru_stime),
        peak_rss_bytes,
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn sample() -> Option<Sample> {
    None
}

pub(super) fn measure(start: Option<Sample>) -> Option<(i64, i64)> {
    let start = start?;
    let end = sample()?;
    let delta = end.cpu_us.checked_sub(start.cpu_us)?;
    if delta < 0 {
        return None;
    }
    Some((i64::try_from(delta / 1_000).ok()?, end.peak_rss_bytes))
}

pub(super) async fn save(database: &SqlitePool, job: &Claimed, sample: Option<(i64, i64)>) {
    let Some((cpu_ms, peak_rss_bytes)) = sample else {
        return;
    };
    // Best effort: never turn missing telemetry into a failed recommendation,
    // and don't wait through the normal database busy timeout for metrics.
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(12),
        sqlx::query(
            "UPDATE recommendation_job_history SET process_cpu_ms=?,process_peak_rss_bytes=?
             WHERE job_id=? AND fence=? AND finish_ms IS NOT NULL",
        )
        .bind(cpu_ms)
        .bind(peak_rss_bytes)
        .bind(&job.id)
        .bind(job.fence)
        .execute(database),
    )
    .await;
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn linux_exposes_nonnegative_process_cpu_and_resident_peak() {
        let (cpu_ms, peak_rss_bytes) = measure(sample()).expect("Linux process sample");
        assert!(cpu_ms >= 0);
        assert!(peak_rss_bytes >= 1_024);
        assert_eq!(peak_rss_bytes % 1_024, 0);
    }
}
