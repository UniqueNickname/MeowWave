use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{release_import, search_key, Catalog};
use crate::auth::{now_ms, AuthFailure};
use crate::metadata::{MusicBrainz, Recording, Tag};

const DAY_MS: i64 = 86_400_000;
const RETRY_MS: i64 = 900_000;

pub(super) async fn refresh_relations(catalog: &Catalog) -> Result<(), AuthFailure> {
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(());
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String)> = sqlx::query_as(
        "WITH interest(artist_id) AS (
            SELECT entity_id FROM followed_artists WHERE active = 1
            UNION
            SELECT c.artist_id FROM likes l
            JOIN recording_credits c ON c.recording_id = l.entity_id
            WHERE l.active = 1 AND c.role = 'credited'
            UNION
            SELECT json_extract(a.value, '$.id') FROM taste_profiles p,
                json_each(p.profile, '$.short.artists') a
            WHERE p.valid_until > ?
         )
         SELECT d.artist_id, d.discovery_id FROM interest i
         JOIN discovery_artist_identities d ON d.artist_id = i.artist_id
         LEFT JOIN recommendation_artist_relation_refresh f ON f.artist_id = i.artist_id
         WHERE coalesce(f.refresh_after, 0) <= ?
         ORDER BY f.refresh_after, d.artist_id LIMIT 1",
    )
    .bind(now)
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((id, discovery_id)) = seed else {
        return Ok(());
    };
    let related = provider.related_artists(&discovery_id).await;
    let next = now
        + if related.is_ok() {
            7 * DAY_MS
        } else {
            RETRY_MS
        };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO recommendation_artist_relation_refresh VALUES (?, ?)
         ON CONFLICT(artist_id) DO UPDATE SET refresh_after = excluded.refresh_after",
    )
    .bind(&id)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    if let Ok(related) = related {
        sqlx::query("DELETE FROM recommendation_artist_relations WHERE artist_id = ?")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        for artist in related {
            sqlx::query(
                "INSERT OR IGNORE INTO recommendation_artist_relations
                 SELECT ?, d.artist_id FROM discovery_artist_identities d
                 WHERE d.discovery_id = ? AND d.artist_id <> ?",
            )
            .bind(&id)
            .bind(artist.id)
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn refresh(catalog: &Catalog) -> Result<(), AuthFailure> {
    let Some(provider) = catalog
        .metadata
        .as_ref()
        .filter(|p| p.ready_for_background())
    else {
        return Ok(());
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String)> = sqlx::query_as(
        "WITH interest(artist_id) AS (
             SELECT entity_id FROM followed_artists WHERE active = 1
             UNION
             SELECT c.artist_id FROM likes l
             JOIN recording_credits c ON c.recording_id = l.entity_id
             WHERE l.active = 1 AND c.role = 'credited'
             UNION
             SELECT json_extract(a.value, '$.id') FROM taste_profiles p,
                json_each(p.profile, '$.short.artists') a
             WHERE p.valid_until > ?
         )
         SELECT e.artist_id, e.external_id FROM interest i
         JOIN catalog_external_ids e ON e.artist_id = i.artist_id AND e.provider = 'musicbrainz'
         LEFT JOIN recommendation_artist_metadata m ON m.artist_id = i.artist_id
         WHERE coalesce(m.refresh_after, 0) <= ?
         ORDER BY m.refresh_after, e.artist_id LIMIT 1",
    )
    .bind(now)
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((artist_id, mbid)) = seed else {
        return Ok(());
    };
    let mbid = Uuid::parse_str(&mbid).map_err(|_| AuthFailure::Unavailable)?;
    let (recordings, tags) = fetch(provider, mbid).await;
    let next = now
        + if recordings.is_some() && tags.is_some() {
            DAY_MS
        } else {
            RETRY_MS
        };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query(
        "INSERT INTO recommendation_artist_metadata (artist_id, refresh_after) VALUES (?, ?)
         ON CONFLICT(artist_id) DO UPDATE SET refresh_after = excluded.refresh_after",
    )
    .bind(&artist_id)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    if let Some(recordings) = recordings {
        for recording in recordings.into_iter().take(25) {
            if !recording
                .artist_credit
                .iter()
                .any(|credit| credit.artist.id == mbid)
            {
                continue;
            }
            release_import::recording(&mut tx, &recording, &[], now).await?;
        }
    }
    if let Some(tags) = tags {
        replace_tags(&mut tx, &artist_id, tags).await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn fetch(provider: &MusicBrainz, id: Uuid) -> (Option<Vec<Recording>>, Option<Vec<Tag>>) {
    let recordings = provider
        .artist_recordings(id)
        .await
        .ok()
        .and_then(|result| (!result.stale).then_some(result.data))
        .flatten()
        .map(|page| page.recordings);
    let tags = provider
        .artist_tags(id)
        .await
        .ok()
        .and_then(|result| (!result.stale).then_some(result.data))
        .flatten()
        .map(|artist| artist.tags);
    (recordings, tags)
}

async fn replace_tags(
    db: &mut SqliteConnection,
    id: &str,
    mut tags: Vec<Tag>,
) -> Result<(), AuthFailure> {
    sqlx::query("DELETE FROM artist_tags WHERE artist_id = ?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    tags.retain(|tag| tag.count > 0);
    tags.sort_by(|a, b| b.count.cmp(&a.count).then(a.name.cmp(&b.name)));
    let max = tags.first().map_or(1, |tag| tag.count);
    for tag in tags.into_iter().take(20) {
        let name = search_key(&tag.name);
        if name.is_empty() || name.chars().count() > 100 {
            continue;
        }
        let weight = (tag.count as f64 / max as f64).max(0.000001);
        sqlx::query(
            "INSERT INTO artist_tags VALUES (?, ?, ?)
            ON CONFLICT(artist_id, tag) DO UPDATE SET weight = max(weight, excluded.weight)",
        )
        .bind(id)
        .bind(name)
        .bind(weight)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}
