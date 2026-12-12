use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{
    auth::{now_ms, AuthFailure},
    metadata::deezer::DiscoveryArtist,
};

#[derive(Clone, Debug, Deserialize, Serialize, sqlx::FromRow)]
pub(crate) struct ArtistIdentity {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) artwork: Option<String>,
}

pub(crate) async fn get(
    database: &mut SqliteConnection,
    id: &str,
) -> Result<ArtistIdentity, AuthFailure> {
    sqlx::query_as(
        "SELECT a.id,a.name,d.discovery_id,d.artwork FROM artists a
         LEFT JOIN discovery_artist_identities d ON d.artist_id=a.id WHERE a.id=?",
    )
    .bind(id)
    .fetch_optional(database)
    .await?
    .ok_or(AuthFailure::ArtistNotFound)
}

pub(super) async fn by_discovery(
    database: &mut SqliteConnection,
    id: &str,
) -> Result<Option<ArtistIdentity>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT a.id,a.name,d.discovery_id,d.artwork FROM discovery_artist_identities d
         JOIN artists a ON a.id=d.artist_id WHERE d.discovery_id=?",
    )
    .bind(id)
    .fetch_optional(database)
    .await?)
}

pub(super) async fn import(
    database: &mut SqliteConnection,
    artist: DiscoveryArtist,
) -> Result<ArtistIdentity, AuthFailure> {
    if let Some(mut identity) = by_discovery(database, &artist.id).await? {
        if identity.artwork.is_none() && artist.artwork.is_some() {
            sqlx::query(
                "UPDATE discovery_artist_identities SET artwork = ? WHERE discovery_id = ?",
            )
            .bind(&artist.artwork)
            .bind(&artist.id)
            .execute(&mut *database)
            .await?;
            identity.artwork = artist.artwork;
        }
        return Ok(identity);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,?,?,?)")
        .bind(&id)
        .bind(&artist.name)
        .bind(super::search_key(&artist.name))
        .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
        .execute(&mut *database)
        .await?;
    sqlx::query(
        "INSERT INTO discovery_artist_identities (discovery_id,artist_id,artwork) VALUES (?,?,?)",
    )
    .bind(&artist.id)
    .bind(&id)
    .bind(&artist.artwork)
    .execute(&mut *database)
    .await?;
    get(database, &id).await
}
