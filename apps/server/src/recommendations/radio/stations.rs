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
    let station: Option<String> = sqlx::query_scalar(
        "SELECT id FROM radio_stations WHERE user_id = ? AND seed_kind = ? AND seed_id = ?",
    )
    .bind(&account.user_id)
    .bind(seed_kind.as_str())
    .bind(seed_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(id) = station {
        // Явный запуск повышает daily-станцию до пользовательской (RADIO.md:
        // история хранит источник запуска), и задача radio_seeds её не удаляет.
        sqlx::query("UPDATE radio_stations SET updated_at = ?, source = 'user' WHERE id = ?")
            .bind(now)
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
