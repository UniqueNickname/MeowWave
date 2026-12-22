use super::*;

const LIMIT: usize = 50;

const DOWNLOADED_ALBUMS: &str = "WITH RECURSIVE ready(id) AS (
    SELECT recording_id FROM managed_audio
    UNION
    SELECT json_extract(r.payload,'$.recording_id')
      FROM ready JOIN cached_entities r ON r.kind='recording_redirect' AND r.entity_id=ready.id
     WHERE json_type(r.payload,'$.recording_id')='text'
    UNION
    SELECT r.entity_id FROM ready JOIN cached_entities r
      ON r.kind='recording_redirect' AND json_extract(r.payload,'$.recording_id')=ready.id
), evidence(release_id, album_id, track_id) AS MATERIALIZED (
    SELECT json_extract(catalog_payload,'$.metadata.release_id'),
           json_extract(catalog_payload,'$.metadata.discovery_album_id'),
           json_extract(catalog_payload,'$.metadata.discovery_id')
      FROM managed_audio WHERE catalog_payload IS NOT NULL
    UNION
    SELECT json_extract(r.payload,'$.metadata.release_id'),
           json_extract(r.payload,'$.metadata.discovery_album_id'),
           json_extract(r.payload,'$.metadata.discovery_id')
      FROM ready JOIN cached_entities r ON r.kind='recording' AND r.entity_id=ready.id
    UNION
    SELECT NULL, json_extract(o.display_metadata,'$.album_id'),
           json_extract(o.display_metadata,'$.discovery_id')
      FROM ready JOIN provider_observations o ON o.device_id=?4 AND o.recording_id=ready.id
     WHERE o.display_metadata IS NOT NULL
), candidates AS MATERIALIZED (
    SELECT r.entity_id, json_extract(r.payload,'$.release') AS body,
           coalesce(json_extract(r.payload,'$.release.group_id'),r.entity_id) AS family,
           CASE
             WHEN EXISTS (
                SELECT 1 FROM json_each(r.payload,'$.tracks') t JOIN ready
                  ON ready.id=CASE WHEN t.type='object' THEN json_extract(t.value,'$.recording_id') END
             ) THEN 1
             WHEN EXISTS (
                SELECT 1 FROM evidence e WHERE e.release_id=r.entity_id
                  OR e.album_id=json_extract(r.payload,'$.release.discovery_id')
             ) THEN 2
             WHEN EXISTS (
                SELECT 1 FROM json_each(r.payload,'$.tracks') t JOIN cached_entities c
                  ON c.kind='recording'
                  AND c.entity_id=CASE WHEN t.type='object' THEN json_extract(t.value,'$.recording_id') END
                JOIN evidence e ON e.track_id=json_extract(c.payload,'$.metadata.discovery_id')
             ) THEN 3
           END AS rank
      FROM cached_entities r WHERE r.kind='release'
       AND json_extract(r.payload,'$.release.type')='album'
       AND EXISTS(SELECT 1 FROM json_each(r.payload,'$.release.artists') credit
                  WHERE credit.type='object' AND json_extract(credit.value,'$.discovery_id')=?1)
), editions AS (
    SELECT entity_id,body,row_number() OVER(PARTITION BY family ORDER BY rank,entity_id) AS edition
      FROM candidates WHERE rank IS NOT NULL
)
SELECT entity_id,body FROM editions WHERE edition=1 AND entity_id>?2 ORDER BY entity_id LIMIT ?3";

async fn albums(
    db: &mut SqliteConnection,
    artist: &str,
    after: &str,
    device: Uuid,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    // A saved album is not necessarily downloaded. File-backed canonical links,
    // redirect aliases and exact Deezer IDs are evidence; display names are not.
    sqlx::query_as(DOWNLOADED_ALBUMS)
        .bind(artist)
        .bind(after)
        .bind((LIMIT + 1) as i64)
        .bind(device.to_string())
        .fetch_all(db)
        .await
}

pub(super) async fn page(
    state: &AuthClient,
    session: &Session,
    artist: &str,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    if !meowwave_native_music::discovery_id::Entity::Artist.valid(artist) {
        return Err(AuthError::ValidationFailed);
    }
    let tag = format!("offline-artist:{artist}:");
    let after = cursor
        .map(|cursor| {
            cursor
                .strip_prefix(&tag)
                .filter(|id| Uuid::parse_str(id).is_ok())
                .ok_or(AuthError::ValidationFailed)
        })
        .transpose()?
        .unwrap_or("");
    let mut db = open_offline_database(state, session).await?;
    let mut rows = albums(&mut db, artist, after, session.device)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let more = rows.len() > LIMIT;
    rows.truncate(LIMIT);
    let next_cursor = rows
        .last()
        .filter(|_| more)
        .map(|(id, _)| format!("{tag}{id}"));
    let items = rows
        .into_iter()
        .map(|(_, payload)| {
            serde_json::from_str::<Release>(&payload)
                .map(|release| CatalogEntry::Release { release })
                .map_err(|_| AuthError::SyncStorageUnavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CatalogPage {
        items,
        next_cursor,
        release: None,
        cached: true,
        likes_pending: false,
        snapshot_status: None,
        suggested_query: None,
        catalog_entity: None,
        device_snapshot: false,
    })
}

#[cfg(test)]
mod tests;
