//! Shared read model for every catalog recording consumer.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;

pub(super) type ArtistRow = (
    String,
    String,
    Option<String>,
    String,
    Option<String>,
    Option<String>,
);

#[derive(Deserialize, Serialize)]
pub(super) struct TrackMetadata {
    revision: i64,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_album_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork_url: Option<String>,
}

/// Publish changes to the common read model in the same transaction as evidence.
pub(super) async fn publish_update(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let revision: i64 = sqlx::query_scalar(
        "UPDATE recordings SET revision=revision+1 WHERE id=? AND merged_to IS NULL
         RETURNING revision",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    let track = super::resolve_track(db, id)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    sqlx::query(
        "INSERT INTO change_log (scope,kind,entity_key,version,payload,operation,created_at)
         VALUES ('catalog','recording',?,?,?,'upsert',?)",
    )
    .bind(id)
    .bind(revision)
    .bind(serde_json::to_string(&track).map_err(|_| AuthFailure::Unavailable)?)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests;
