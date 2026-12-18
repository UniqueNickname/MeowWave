use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::models::SeedKind;
use crate::recommendations::CONFIG_VERSION;
use sqlx::SqliteConnection;
use uuid::Uuid;

pub(crate) async fn open_station(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    seed_kind: SeedKind,
    seed_id: &str,
    now: i64,
) -> Result<String, AuthFailure> {
    let exists: bool = match seed_kind {
        SeedKind::Recording => {
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ? AND merged_to IS NULL)",
            )
            .bind(seed_id)
            .fetch_one(&mut *transaction)
            .await?
        }
        SeedKind::Artist => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?)")
                .bind(seed_id)
                .fetch_one(&mut *transaction)
                .await?
        }
    };
    if !exists {
        return Err(match seed_kind {
            SeedKind::Recording => AuthFailure::TrackNotFound,
            SeedKind::Artist => AuthFailure::ArtistNotFound,
        });
    }
    let station = find_station(transaction, &account.user_id, seed_kind, seed_id).await?;
    if let Some(id) = station {
        // Явный запуск повышает daily-станцию до пользовательской (RADIO.md:
        // история хранит источник запуска), и задача radio_seeds её не удаляет.
        sqlx::query(
            "UPDATE radio_stations SET updated_at = ?, source = 'user', seed_id=? WHERE id = ?",
        )
        .bind(now)
        .bind(seed_id)
        .bind(&id)
        .execute(&mut *transaction)
        .await?;
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO radio_stations (id, user_id, seed_kind, seed_id, config_version, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&account.user_id)
    .bind(seed_kind.as_str())
    .bind(seed_id)
    .bind(CONFIG_VERSION)
    .bind(now)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    Ok(id)
}

pub(crate) async fn find_station(
    db: &mut SqliteConnection,
    user: &str,
    kind: SeedKind,
    canonical: &str,
) -> Result<Option<String>, AuthFailure> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE aliases(id) AS (
            SELECT ?3
            UNION SELECT r.id FROM recordings r JOIN aliases a ON r.merged_to=a.id
              WHERE ?2='recording'
         )
         SELECT s.id FROM radio_stations s JOIN aliases a ON a.id=s.seed_id
         WHERE s.user_id=?1 AND s.seed_kind=?2 ORDER BY (s.seed_id=?3) DESC,
               (s.source='user') DESC,s.created_at,s.id LIMIT 1",
    )
    .bind(user)
    .bind(kind.as_str())
    .bind(canonical)
    .fetch_optional(db)
    .await?)
}
