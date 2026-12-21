use axum::http::HeaderMap;
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{artist_identity, release_import, search_key, Catalog};
use crate::auth::{now_ms, require_active, AuthFailure};
use crate::metadata::deezer::{ArtistRadioMetadata, Deezer, DiscoveryQuery, DiscoveryTrack, Scope};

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
        Some(data) => store(&mut tx, data, now_ms().ok_or(AuthFailure::Unavailable)?).await?,
        None => existing.ok_or(AuthFailure::Unavailable)?,
    };
    tx.commit().await?;
    Ok(identity)
}

pub(super) async fn refresh(
    catalog: &Catalog,
    id: &str,
    artist: &str,
    provider_id: Option<&str>,
    now: i64,
) -> Result<(), AuthFailure> {
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(());
    };
    let discovered;
    let provider_id = match provider_id {
        Some(id) => Some(id),
        None => {
            discovered = search_artist(provider, artist).await;
            discovered.as_deref()
        }
    };
    let result = match provider_id {
        Some(provider_id) => provider.artist_radio(provider_id).await.ok(),
        None => None,
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    match result {
        Some(data) => {
            let stored_at = now_ms().ok_or(AuthFailure::Unavailable)?;
            let next = stored_at
                + if data.partial || data.tracks.is_empty() {
                    RETRY_MS
                } else {
                    DAY_MS
                };
            let discovered = store(&mut tx, data, stored_at).await?;
            if discovered.id != id {
                // A unique name match is discovery evidence, not an identity merge.
                // Keep the original artist's neighborhood connected to imported tracks.
                sqlx::query(
                    "INSERT OR IGNORE INTO recommendation_artist_relations
                     SELECT ?1, ?2 WHERE ?1 <> ?2
                     UNION
                     SELECT ?1, related_artist_id FROM recommendation_artist_relations
                     WHERE artist_id = ?2 AND related_artist_id <> ?1",
                )
                .bind(id)
                .bind(&discovered.id)
                .execute(&mut *tx)
                .await?;
                schedule(&mut tx, id, next).await?;
            }
        }
        None => {
            if crate::metadata::debug_enabled() {
                eprintln!("Recommendation discovery: artist lookup unavailable; retry scheduled");
            }
            schedule(&mut tx, id, now + RETRY_MS).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

// Network work happens before the recommendation transaction begins.
pub(super) async fn refresh_for_radio(
    catalog: &Catalog,
    seed: &str,
    recording: bool,
) -> Result<(), AuthFailure> {
    if catalog.discovery.is_none() {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let artist: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT a.id, a.name, d.discovery_id FROM artists a
         LEFT JOIN canonical_discovery_artist_identities d ON d.artist_id = a.id
           AND d.discovery_id NOT GLOB '*[^0-9]*'
         LEFT JOIN recommendation_artist_relation_refresh f ON f.artist_id = a.id
         WHERE coalesce(f.refresh_after, 0) <= ?1 AND (
             (NOT ?2 AND a.id = ?3) OR
             (?2 AND EXISTS (SELECT 1 FROM recommendation_credits c
              WHERE c.recording_id = ?3 AND c.artist_id = a.id AND c.role = 'credited'))
         )
         ORDER BY f.refresh_after, a.id LIMIT 1",
    )
    .bind(now)
    .bind(recording)
    .bind(seed)
    .fetch_optional(&catalog.database)
    .await?;
    if let Some((id, name, provider_id)) = artist {
        refresh(catalog, &id, &name, provider_id.as_deref(), now).await?;
    }
    Ok(())
}

pub(super) async fn search_artist(provider: &Deezer, artist: &str) -> Option<String> {
    let result = provider
        .discover(DiscoveryQuery {
            q: Some(artist.chars().take(200).collect()),
            scope: Scope::Artist,
            id: None,
            offset: 0,
        })
        .await
        .ok()?;
    let key = search_key(artist);
    let mut exact = result
        .artists
        .into_iter()
        .filter(|hit| search_key(&hit.name) == key);
    let first = exact.next()?;
    // Use this only to find candidates. A matching name cannot merge artist identities.
    exact.next().is_none().then_some(first.id)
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
    let incomplete = data.partial || data.tracks.is_empty();
    let count = data.tracks.len();
    for track in data.tracks {
        import_recording(db, track, now).await?;
    }
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Recommendation discovery: refreshed artist catalog (tracks={count}, partial={incomplete})"
        );
    }
    schedule(
        db,
        &seed.id,
        now + if incomplete { RETRY_MS } else { DAY_MS },
    )
    .await?;
    Ok(seed)
}

pub(super) fn discovery_recording_id(provider_id: &str) -> String {
    let key = meowwave_native_music::discovery_id::recording_key(provider_id);
    Uuid::new_v5(&Uuid::NAMESPACE_URL, key.as_bytes()).to_string()
}

pub(super) async fn import_recording(
    db: &mut SqliteConnection,
    track: DiscoveryTrack,
    now: i64,
) -> Result<(), AuthFailure> {
    let id = discovery_recording_id(&track.id);
    let artist = if meowwave_native_music::discovery_id::Entity::Track
        .khinsider_key(&track.id)
        .is_some()
        && track.artist.id.is_empty()
    {
        None
    } else {
        Some(artist_identity::import(db, track.artist).await?)
    };
    let contributors = track.contributors.unwrap_or_default();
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
        if let Some(album) = &track.album {
            let updated = sqlx::query(
                "UPDATE metadata_evidence
                 SET value = json_patch(
                     CASE WHEN json_extract(value, '$.album_id') = ? THEN value
                          ELSE json_remove(value, '$.artwork_url') END, ?),
                     observed_at = ?
                 WHERE kind = 'recording' AND entity_id = ? AND field = 'metadata' AND origin = ?
                    AND value <> json_patch(
                        CASE WHEN json_extract(value, '$.album_id') = ? THEN value
                             ELSE json_remove(value, '$.artwork_url') END, ?)",
            )
            .bind(&album.id)
            .bind(album_metadata(album).to_string())
            .bind(now)
            .bind(&id)
            .bind(super::metadata_api::discovery::origin(&track.id))
            .bind(&album.id)
            .bind(album_metadata(album).to_string())
            .execute(&mut *db)
            .await?;
            if updated.rows_affected() > 0 {
                super::projection::publish_update(db, &id, now).await?;
            }
        }
        return Ok(());
    }
    let mut seen = std::collections::HashSet::new();
    if let Some(artist) = artist {
        sqlx::query("INSERT INTO recording_credits VALUES (?, 1, ?, 'credited')")
            .bind(&id)
            .bind(&artist.id)
            .execute(&mut *db)
            .await?;
        seen.insert(artist.id);
    }
    for contributor in contributors.into_iter().take(19) {
        let contributor = artist_identity::import(db, contributor).await?;
        if seen.insert(contributor.id.clone()) {
            sqlx::query("INSERT INTO recording_credits VALUES (?, ?, ?, 'credited')")
                .bind(&id)
                .bind(seen.len() as i64)
                .bind(contributor.id)
                .execute(&mut *db)
                .await?;
        }
    }
    let mut metadata = track
        .album
        .as_ref()
        .map_or_else(|| json!({}), album_metadata);
    metadata["discovery_id"] = json!(track.id);
    sqlx::query(
        "INSERT INTO metadata_evidence (id, kind, entity_id, field, value, origin, confidence, observed_at)
         VALUES (?, 'recording', ?, 'metadata', ?, ?, 1, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&id)
    .bind(metadata.to_string()).bind(super::metadata_api::discovery::origin(&track.id))
    .bind(now)
    .execute(&mut *db)
    .await?;
    release_import::publish_new_recording(db, &id, now).await
}

fn album_metadata(album: &crate::metadata::deezer::DiscoveryAlbum) -> serde_json::Value {
    let mut metadata = json!({"album_id": album.id, "album_title": album.title});
    if let Some(artwork) = &album.artwork {
        metadata["artwork_url"] = json!(artwork);
    }
    metadata
}
