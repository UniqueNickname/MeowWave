use std::collections::BTreeMap;

use meowwave_native_music::catalog_snapshot::signals::SignalError;
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::super::{release_import::publish_new_recording, resolve_track, search_key, Track};
use super::snapshot::Row;
use crate::auth::{now_ms, AuthFailure};

pub(super) enum Exact {
    Missing,
    Unverified,
    Verified(Box<Track>),
}

pub(super) async fn has_exact(db: &mut SqliteConnection, key: &str) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM catalog_external_ids
         WHERE provider='spotify' AND entity_kind='recording' AND external_id=?)",
    )
    .bind(key)
    .fetch_one(db)
    .await?)
}

pub(super) async fn exact(db: &mut SqliteConnection, key: &str) -> Result<Exact, AuthFailure> {
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT recording_id, verified FROM catalog_external_ids
         WHERE provider='spotify' AND entity_kind='recording' AND external_id=?",
    )
    .bind(key)
    .fetch_optional(&mut *db)
    .await?;
    match row {
        Some((id, true)) => Ok(Exact::Verified(Box::new(
            resolve_track(db, &id)
                .await?
                .ok_or(AuthFailure::Unavailable)?,
        ))),
        Some((_, false)) => Ok(Exact::Unverified),
        None => Ok(Exact::Missing),
    }
}

pub(super) async fn revision(db: &mut SqliteConnection, id: Uuid) -> Result<i64, AuthFailure> {
    Ok(
        sqlx::query_scalar("SELECT revision FROM recordings WHERE id=?")
            .bind(id.to_string())
            .fetch_one(db)
            .await?,
    )
}

pub(super) enum Match {
    Missing,
    Ambiguous,
    Verified(Box<Track>),
}

pub(super) async fn match_isrc(
    db: &mut SqliteConnection,
    row: &Row,
    unique_snapshot: bool,
) -> Result<Match, AuthFailure> {
    let Some(isrc) = &row.isrc else {
        return Ok(Match::Missing);
    };
    let candidates: Vec<(String, bool)> = sqlx::query_as(
        "SELECT e.entity_id, max(e.locked_by IS NOT NULL OR
             (e.origin IN ('musicbrainz', 'local_catalog') AND e.confidence > 0))
         FROM catalog_isrc_evidence f JOIN metadata_evidence e ON e.id=f.evidence_id
         WHERE f.isrc=? GROUP BY e.entity_id LIMIT 17",
    )
    .bind(isrc)
    .fetch_all(&mut *db)
    .await?;
    if candidates.is_empty() {
        return Ok(Match::Missing);
    }
    if candidates.len() >= 17 || !unique_snapshot {
        return Ok(Match::Ambiguous);
    }
    let mut distinct = BTreeMap::new();
    for (id, trusted) in candidates {
        // Stale evidence or a broken redirect cannot be used as proof.
        let Some(track) = resolve_track(db, &id).await? else {
            return Ok(Match::Ambiguous);
        };
        distinct
            .entry(track.id)
            .and_modify(|(_, trusted_before)| *trusted_before |= trusted)
            .or_insert((track, trusted));
    }
    if distinct.len() != 1 {
        return Ok(Match::Ambiguous);
    }
    let (track, trusted) = distinct
        .into_values()
        .next()
        .ok_or(AuthFailure::Unavailable)?;
    let artist_matches = track.artists.len() == 1
        && row.artist_id.is_some()
        && row
            .artist_display
            .as_deref()
            .is_some_and(|name| search_key(name) == search_key(&track.artists[0].name));
    // Both records have the same entire title, never a version-stripped title.
    // Seed has no version or edition proof, so don't pair with a declared one.
    if !trusted
        || !artist_matches
        || search_key(&row.title) != search_key(&track.title)
        || track.version_kind != "unknown"
        || !track
            .duration_ms
            .zip(row.duration_ms)
            .is_some_and(|(a, b)| a.abs_diff(b) <= 2_000)
        || track
            .explicit
            .zip(row.explicit)
            .is_some_and(|(a, b)| a != b)
    {
        return Ok(Match::Ambiguous);
    }
    let blocked: bool = sqlx::query_scalar(
        "WITH RECURSIVE family(id) AS (SELECT ? UNION
              SELECT r.id FROM recordings r JOIN family f ON f.id=r.merged_to)
         SELECT EXISTS(SELECT 1 FROM catalog_external_ids x JOIN family f ON f.id=x.recording_id
                       WHERE x.provider='spotify')
             OR EXISTS(SELECT 1 FROM release_tracks t JOIN family f ON f.id=t.recording_id)
             OR EXISTS(SELECT 1 FROM metadata_evidence e JOIN family f ON f.id=e.entity_id
                       WHERE e.kind='recording' AND e.locked_by IS NOT NULL)
             OR EXISTS(SELECT 1 FROM catalog_isrc_evidence i
                       JOIN metadata_evidence e ON e.id=i.evidence_id JOIN family f ON f.id=e.entity_id
                       WHERE i.isrc<>?)",
    )
    .bind(track.id.to_string())
    .bind(isrc)
    .fetch_one(db)
    .await?;
    Ok(if blocked {
        Match::Ambiguous
    } else {
        Match::Verified(Box::new(track))
    })
}

pub(super) async fn remember(
    db: &mut SqliteConnection,
    key: &str,
    id: Uuid,
    row: &Row,
    snapshot: &str,
    provisional: bool,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO catalog_external_ids (provider, entity_kind, external_id, recording_id, verified)
         VALUES ('spotify','recording',?,?,1)",
    ).bind(key).bind(id.to_string()).execute(&mut *db).await?;
    for (field, value) in [
        (
            "local_catalog_ref",
            Some(json!({
                "external_id": key, "snapshot_id": snapshot, "provisional": provisional,
                "album_display": row.album_display, "album_external_id": row.album_id,
                "artist_display": row.artist_display, "artist_external_id": row.artist_id,
            })),
        ),
        ("isrc", row.isrc.as_ref().map(|isrc| json!(isrc))),
    ] {
        if let Some(value) = value {
            sqlx::query(
                "INSERT INTO metadata_evidence (id,kind,entity_id,field,value,origin,confidence,observed_at)
                 VALUES (?,'recording',?,?,?,'local_catalog',0.5,?)",
            ).bind(Uuid::new_v4().to_string()).bind(id.to_string()).bind(field)
                .bind(value.to_string()).bind(now_ms().ok_or(AuthFailure::Unavailable)?).execute(&mut *db).await?;
        }
    }
    Ok(())
}

pub(super) async fn create(
    db: &mut SqliteConnection,
    key: &str,
    row: &Row,
    snapshot: &str,
) -> Result<Track, AuthFailure> {
    let id = Uuid::new_v4();
    let id_str = id.to_string();
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,explicit,version_kind,added_at,revision)
         VALUES (?,?,?,?,?,'unknown',?,1)",
    ).bind(&id_str).bind(&row.title).bind(search_key(&row.title)).bind(row.duration_ms)
        .bind(row.explicit).bind(now).execute(&mut *db).await?;
    if let Some((external, name)) = row.artist_id.as_ref().zip(row.artist_display.as_ref()) {
        let mapped: Option<String> = sqlx::query_scalar(
            "SELECT artist_id FROM local_catalog_artist_ids WHERE namespace='spotify' AND external_id=?",
        ).bind(external).fetch_optional(&mut *db).await?;
        let artist = match mapped {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4().to_string();
                sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,?,?,?)")
                    .bind(&id)
                    .bind(name)
                    .bind(search_key(name))
                    .bind(now)
                    .execute(&mut *db)
                    .await?;
                sqlx::query("INSERT INTO local_catalog_artist_ids VALUES ('spotify',?,?)")
                    .bind(external)
                    .bind(&id)
                    .execute(&mut *db)
                    .await?;
                id
            }
        };
        sqlx::query("INSERT INTO recording_credits VALUES (?,1,?,'credited')")
            .bind(&id_str)
            .bind(artist)
            .execute(&mut *db)
            .await?;
    }
    remember(db, key, id, row, snapshot, true).await?;
    publish_new_recording(db, &id_str, now).await?;
    resolve_track(db, &id_str)
        .await?
        .ok_or(AuthFailure::Unavailable)
}

pub(super) async fn provisional(db: &mut SqliteConnection, id: Uuid) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM metadata_evidence WHERE kind='recording'
         AND entity_id=? AND field='local_catalog_ref' AND origin='local_catalog'
         AND json_extract(value, '$.provisional')=1)",
    )
    .bind(id.to_string())
    .fetch_one(db)
    .await?)
}

/// Read-only adapter for the shared signal provider. Pass a read transaction for
/// a consistent batch; it never creates identities or authorizes playback.
pub async fn verified_recommendation_links(
    db: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<BTreeMap<String, String>, SignalError> {
    use meowwave_native_music::catalog_snapshot::{signals::MAX_FEATURE_BATCH, valid_external_id};

    if ids.len() > MAX_FEATURE_BATCH {
        return Err(SignalError::Limit);
    }
    let mut result = BTreeMap::new();
    for input in ids {
        let input = input.to_string();
        let Some(track) = resolve_track(db, &input)
            .await
            .map_err(|_| SignalError::Unavailable)?
        else {
            continue;
        };
        if provisional(db, track.id)
            .await
            .map_err(|_| SignalError::Unavailable)?
        {
            continue;
        }
        // Only the current recording's links participate. Do not guess from
        // ISRC, titles, import history or external IDs of retired variants.
        let links: Vec<(String, bool)> = sqlx::query_as(
            "SELECT external_id,verified FROM catalog_external_ids
             WHERE provider='spotify' AND entity_kind='recording' AND recording_id=?
             LIMIT 2",
        )
        .bind(track.id.to_string())
        .fetch_all(&mut *db)
        .await
        .map_err(|_| SignalError::Unavailable)?;
        if let [(key, true)] = links.as_slice() {
            if valid_external_id(key) {
                result.insert(input, key.clone());
            }
        }
    }
    Ok(result)
}
