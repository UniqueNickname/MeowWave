use super::*;
use axum::{extract::rejection::JsonRejection, Json};
use meowwave_native_music::source_statistics::{StorageSample, MAX_STORAGE_SAMPLE_MS};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::now_ms;

const WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
pub(super) const LIMIT: i64 = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::storage_coordination) struct Input {
    generation: i64,
    job_id: String,
    fence: i64,
    samples: Vec<StorageSample>,
}

pub(in crate::storage_coordination) async fn record(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !super::super::queue::valid_lease(&input.job_id, input.fence)
        || !(1..=7).contains(&input.samples.len())
        || input
            .samples
            .iter()
            .any(|sample| sample.elapsed_ms > MAX_STORAGE_SAMPLE_MS)
        || !input.samples.iter().enumerate().all(|(index, sample)| {
            !input.samples[..index]
                .iter()
                .any(|earlier| earlier.provider == sample.provider)
        })
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = super::super::nodes::authenticate_node(&mut tx, &headers, input.generation).await?;
    let live: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_jobs WHERE id=? AND fence=?
                       AND node_id=? AND lease_generation=? AND kind IN ('audio','resolve')
                       AND status='running' AND lease_until>?)",
    )
    .bind(&input.job_id)
    .bind(input.fence)
    .bind(node)
    .bind(input.generation)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    if !live {
        return Err(AuthFailure::SyncConflict);
    }
    let key = Uuid::new_v5(
        &Uuid::NAMESPACE_OID,
        format!("{}:{}", input.job_id, input.fence).as_bytes(),
    );
    insert(&mut tx, key, &input.samples, now).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(serde_json::json!({"recorded": true})),
    ))
}

async fn insert(
    db: &mut SqliteConnection,
    key: Uuid,
    samples: &[StorageSample],
    now: i64,
) -> Result<(), sqlx::Error> {
    for sample in samples {
        sqlx::query(
            "INSERT INTO storage_source_samples (operation_key,provider,outcome,elapsed_ms,observed_at_ms)
             VALUES (?,?,?,?,?) ON CONFLICT(operation_key,provider) DO NOTHING",
        )
        .bind(key.to_string())
        .bind(sample.provider.as_str())
        .bind(sample.outcome.as_str())
        .bind(sample.elapsed_ms)
        .bind(now)
        .execute(&mut *db)
        .await?;
    }
    sqlx::query(
        "DELETE FROM storage_source_samples WHERE observed_at_ms<=?
         OR rowid IN (SELECT rowid FROM storage_source_samples ORDER BY observed_at_ms DESC,rowid DESC LIMIT -1 OFFSET ?)",
    )
    .bind(cutoff(now))
    .bind(LIMIT)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) fn cutoff(now: i64) -> i64 {
    now.saturating_sub(WINDOW_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::{source_statistics::StorageOutcome, MusicProvider};
    use sqlx::Connection;

    #[tokio::test]
    async fn migration_preserves_samples_and_accepts_all_native_providers() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../../migrations/0103_storage_source_statistics.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let key = Uuid::new_v4();
        let first = StorageSample {
            provider: MusicProvider::Youtube,
            outcome: StorageOutcome::Success,
            elapsed_ms: 10,
        };
        insert(&mut db, key, &[first], 1).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../../migrations/0163_storage_source_samples_all_audio.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let samples = [
            MusicProvider::Youtube,
            MusicProvider::Soundcloud,
            MusicProvider::HitmosFm,
            MusicProvider::Bandcamp,
            MusicProvider::Netease,
            MusicProvider::Flacora,
            MusicProvider::Monochrome,
        ]
        .map(|provider| StorageSample {
            provider,
            outcome: StorageOutcome::Unavailable,
            elapsed_ms: 20,
        });
        insert(&mut db, key, &samples, 2).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_source_samples")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(count, 7);
        let outcome: String = sqlx::query_scalar(
            "SELECT outcome FROM storage_source_samples WHERE provider='youtube'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert_eq!(outcome, "success");
    }

    #[tokio::test]
    async fn duplicate_fence_and_provider_do_not_double_count_and_expired_samples_are_purged() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../../migrations/0103_storage_source_statistics.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let key = Uuid::new_v4();
        let row = StorageSample {
            provider: MusicProvider::Youtube,
            outcome: StorageOutcome::Success,
            elapsed_ms: 25,
        };
        insert(&mut db, key, &[row], 1).await.unwrap();
        insert(&mut db, key, &[row], 2).await.unwrap();
        let size: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_source_samples")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(size, 1);
        insert(&mut db, Uuid::new_v4(), &[row], WINDOW_MS + 2)
            .await
            .unwrap();
        let at: Vec<i64> = sqlx::query_scalar("SELECT observed_at_ms FROM storage_source_samples")
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(at, [WINDOW_MS + 2]);
    }
}
