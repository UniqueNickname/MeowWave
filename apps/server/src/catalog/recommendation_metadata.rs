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
    if !provider.available_for_background().await {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String, Option<String>)> = sqlx::query_as(
        "WITH interest(artist_id) AS (
            SELECT entity_id FROM canonical_followed_artists WHERE active = 1
            UNION
            SELECT c.artist_id FROM likes l
            JOIN recommendation_credits c ON c.recording_id = l.entity_id
            WHERE l.active = 1 AND c.role = 'credited'
            UNION
            SELECT json_extract(a.value, '$.id') FROM taste_profiles p,
                json_each(p.profile, '$.short.artists') a
            WHERE p.valid_until > ?1
            UNION
            SELECT json_extract(a.value, '$.id') FROM taste_profiles p,
                json_each(p.profile, '$.long.artists') a
            WHERE p.valid_until > ?1
            UNION
            SELECT c.artist_id FROM playback_attempts p
            JOIN recommendation_credits c ON c.recording_id = p.recording_id
            WHERE p.qualified = 1 AND p.terminal IS NOT 'skip'
              AND p.started_at > ?1 - 7776000000 AND c.role = 'credited'
            UNION
            SELECT c.artist_id FROM saved_albums s
            JOIN releases r ON r.group_id = s.entity_id
            JOIN release_tracks t ON t.release_id = r.id
            JOIN recommendation_credits c ON c.recording_id = t.recording_id
            WHERE s.active = 1 AND c.role = 'credited'
            UNION
            SELECT s.seed_id FROM radio_stations s
            WHERE s.source = 'user' AND s.seed_kind = 'artist' AND s.updated_at > ?1 - 86400000
            UNION
            SELECT c.artist_id FROM radio_stations s JOIN recommendation_credits c ON c.recording_id = s.seed_id
            WHERE s.source = 'user' AND s.seed_kind = 'recording' AND s.updated_at > ?1 - 86400000
              AND c.role = 'credited'
         )
         SELECT a.id, a.name, d.discovery_id FROM interest i
         JOIN artists a ON a.id = i.artist_id
         LEFT JOIN canonical_discovery_artist_identities d ON d.artist_id = i.artist_id
           AND d.discovery_id NOT GLOB '*[^0-9]*'
         LEFT JOIN recommendation_artist_relation_refresh f ON f.artist_id = i.artist_id
         WHERE coalesce(f.refresh_after, 0) <= ?1
         ORDER BY f.refresh_after, a.id LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((id, name, discovery_id)) = seed else {
        return Ok(());
    };
    super::recommendation_artists::refresh(catalog, &id, &name, discovery_id.as_deref(), now).await
}

pub(super) async fn refresh(catalog: &Catalog) -> Result<(), AuthFailure> {
    let Some(provider) = catalog.metadata.as_ref() else {
        return Ok(());
    };
    if !provider.available_for_background().await {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String)> = sqlx::query_as(
        "WITH interest(artist_id) AS (
             SELECT entity_id FROM canonical_followed_artists WHERE active = 1
             UNION
             SELECT c.artist_id FROM likes l
             JOIN recommendation_credits c ON c.recording_id = l.entity_id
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
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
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

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    use axum::{http::StatusCode, routing::get, Json, Router};
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use serde_json::json;

    use super::*;
    use crate::{auth::ActiveAccount, recommendations::ensure_runs};

    #[tokio::test]
    async fn imported_provider_track_still_reaches_the_mix_during_an_outage() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("metadata.sqlite"))
            .await
            .unwrap();
        crate::auth::bootstrap_admin(&database, "Owner", "password-for-metadata-test")
            .await
            .unwrap();
        let user_id: String = sqlx::query_scalar("SELECT id FROM users")
            .fetch_one(&database)
            .await
            .unwrap();
        let artist = Uuid::new_v4();
        let canonical_artist = Uuid::new_v4();
        let track = Uuid::new_v4();
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO artists (id, name, sort_key, created_at) VALUES ('{canonical_artist}', 'Artist', 'artist', 1);
             INSERT INTO catalog_external_ids (provider, entity_kind, external_id, artist_id)
             VALUES ('musicbrainz', 'artist', '{artist}', '{canonical_artist}');
             INSERT INTO followed_artists VALUES ('{user_id}', '{canonical_artist}', 1, 1, 1);",
        )))
        .execute(&database)
        .await
        .unwrap();

        let outage = Arc::new(AtomicBool::new(false));
        let offline = Arc::clone(&outage);
        let app = Router::new()
            .route("/recording", get(move || {
                let offline = Arc::clone(&offline);
                async move {
                    if offline.load(Ordering::SeqCst) {
                        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({})));
                    }
                    (StatusCode::OK, Json(json!({"recordings": [{
                        "id": track, "title": "New provider track", "length": 120000,
                        "artist-credit": [{"name": "Artist", "artist": {"id": artist, "name": "Artist"}}]
                    }]})))
                }
            }))
            .route("/artist/{id}", get(move || async move {
                Json(json!({"id": artist, "tags": [{"name": "Ambient", "count": 3}]}))
            }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let provider =
            MusicBrainz::for_local_test(database.clone(), listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let catalog = Catalog {
            artist_evidence_flight: Default::default(),
            smart_search_cache: Default::default(),
            database: database.clone(),
            cursor_cipher: XChaCha20Poly1305::new(&[0; 32].into()),
            bandcamp: None,
            netease: None,
            monochrome: None,
            khinsider: None,
            embedding_attempts: Default::default(),
            embedding_claim_attempts: Default::default(),
            metadata_import_attempts: Default::default(),
            discovery_recording_attempts: Default::default(),
            discovery_artwork_attempts: Default::default(),
            metadata: Some(provider),
            discovery: None,
            artwork: None,
            local_identity: Default::default(),
        };
        refresh(&catalog).await.unwrap();
        let imported: String = sqlx::query_scalar(
            "SELECT recording_id FROM catalog_external_ids WHERE entity_kind = 'recording' AND external_id = ?",
        )
        .bind(track.to_string())
        .fetch_one(&database)
        .await
        .unwrap();

        outage.store(true, Ordering::SeqCst);
        sqlx::raw_sql(
            "UPDATE metadata_provider_cache SET expires_at = observed_at;
             UPDATE recommendation_artist_metadata SET refresh_after = 0;",
        )
        .execute(&database)
        .await
        .unwrap();
        refresh(&catalog).await.unwrap();
        let now = now_ms().unwrap();
        let retry_at: i64 =
            sqlx::query_scalar("SELECT refresh_after FROM recommendation_artist_metadata")
                .fetch_one(&database)
                .await
                .unwrap();
        assert!((now..=now + RETRY_MS).contains(&retry_at));
        let account = ActiveAccount {
            user_id,
            device_id: Uuid::nil().to_string(),
            role: "admin".to_owned(),
        };
        let mut transaction = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
        ensure_runs(&mut transaction, &account, None, now)
            .await
            .unwrap();
        let mix: Vec<String> = sqlx::query_scalar(
            "SELECT i.recording_id FROM recommendation_run_items i JOIN recommendation_runs r ON r.id = i.run_id
             WHERE r.kind = 'daily_mix' AND r.user_id = ?",
        )
        .bind(&account.user_id)
        .fetch_all(&mut *transaction)
        .await
        .unwrap();
        assert_eq!(mix, [imported]);
        server.abort();
    }
}
