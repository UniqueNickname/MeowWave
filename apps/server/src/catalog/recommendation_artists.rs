use axum::http::HeaderMap;
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{artist_identity, release_import, search_key, Catalog};
use crate::auth::{now_ms, require_active, AuthFailure};
use crate::metadata::deezer::{ArtistRadioMetadata, DiscoveryTrack};

#[cfg(test)]
mod tests;

const DAY_MS: i64 = 86_400_000;
const RETRY_MS: i64 = 900_000;

pub(super) async fn prepare(
    catalog: &Catalog,
    provider_id: &str,
    headers: &HeaderMap,
) -> Result<artist_identity::ArtistIdentity, AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let existing = {
        let mut connection = catalog.database.acquire().await?;
        artist_identity::by_discovery(&mut connection, provider_id).await?
    };
    if let Some(identity) = &existing {
        let fresh: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM recommendation_artist_relation_refresh f
                JOIN recording_credits c ON c.artist_id = f.artist_id AND c.role = 'credited'
                JOIN recordings r ON r.id = c.recording_id AND r.merged_to IS NULL
                WHERE f.artist_id = ? AND f.refresh_after > ?)",
        )
        .bind(&identity.id)
        .bind(now)
        .fetch_one(&catalog.database)
        .await?;
        if fresh {
            return Ok(identity.clone());
        }
    }

    let result = match &catalog.discovery {
        Some(provider) => provider.artist_radio(provider_id).await.ok(),
        None => None,
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, headers).await?;
    let identity = match result {
        Some(data) => store(&mut tx, data, now).await?,
        None => existing.ok_or(AuthFailure::Unavailable)?,
    };
    tx.commit().await?;
    Ok(identity)
}

pub(super) async fn refresh(
    catalog: &Catalog,
    id: &str,
    provider_id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(());
    };
    let result = provider.artist_radio(provider_id).await;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    match result {
        Ok(data) => {
            store(&mut tx, data, now).await?;
        }
        Err(_) => schedule(&mut tx, id, now + RETRY_MS).await?,
    }
    tx.commit().await?;
    Ok(())
}

async fn schedule(db: &mut SqliteConnection, artist: &str, at: i64) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO recommendation_artist_relation_refresh VALUES (?, ?)
         ON CONFLICT(artist_id) DO UPDATE SET refresh_after = excluded.refresh_after",
    )
    .bind(artist)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

async fn store(
    db: &mut SqliteConnection,
    data: ArtistRadioMetadata,
    now: i64,
) -> Result<artist_identity::ArtistIdentity, AuthFailure> {
    let seed = artist_identity::import(db, data.artist).await?;
    if let Some(related) = data.related {
        sqlx::query("DELETE FROM recommendation_artist_relations WHERE artist_id = ?")
            .bind(&seed.id)
            .execute(&mut *db)
            .await?;
        for artist in related {
            let other = artist_identity::import(db, artist).await?;
            sqlx::query("INSERT INTO recommendation_artist_relations VALUES (?, ?)")
                .bind(&seed.id)
                .bind(other.id)
                .execute(&mut *db)
                .await?;
        }
    }
    for track in data.tracks {
        import_recording(db, track, now).await?;
    }
    schedule(
        db,
        &seed.id,
        now + if data.partial { RETRY_MS } else { DAY_MS },
    )
    .await?;
    Ok(seed)
}

async fn import_recording(
    db: &mut SqliteConnection,
    track: DiscoveryTrack,
    now: i64,
) -> Result<(), AuthFailure> {
    let key = format!("meowwave/discovery/deezer/recording/{}", track.id);
    let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string();
    let artist = artist_identity::import(db, track.artist).await?;
    let inserted = sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, explicit, added_at, revision)
         VALUES (?, ?, ?, ?, 'unknown', ?, ?, 1) ON CONFLICT(id) DO NOTHING",
    )
    .bind(&id)
    .bind(&track.title)
    .bind(search_key(&track.title))
    .bind(track.duration_ms as i64)
    .bind(track.explicit)
    .bind(now)
    .execute(&mut *db)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    sqlx::query("INSERT INTO recording_credits VALUES (?, 1, ?, 'credited')")
        .bind(&id)
        .bind(artist.id)
        .execute(&mut *db)
        .await?;
    sqlx::query(
        "INSERT INTO metadata_evidence (id, kind, entity_id, field, value, origin, confidence, observed_at)
         VALUES (?, 'recording', ?, 'metadata', ?, 'deezer', 1, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&id)
    .bind(json!({"discovery_id": track.id, "album_id": track.album.map(|album| album.id)}).to_string())
    .bind(now)
    .execute(&mut *db)
    .await?;
    release_import::publish_new_recording(db, &id, now).await
}
