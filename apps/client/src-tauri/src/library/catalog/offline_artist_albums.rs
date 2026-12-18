use super::*;

const LIMIT: usize = 50;

async fn albums(
    db: &mut SqliteConnection,
    artist: &str,
    after: &str,
) -> Result<Vec<(String, String)>, sqlx::Error> {
    // Match exact artist credits and exact recording placements. Saving or liking
    // an album is independent of whether the device has any of its audio.
    sqlx::query_as(
        "WITH RECURSIVE ready(id) AS (
           SELECT recording_id FROM managed_audio
           UNION
           SELECT json_extract(r.payload,'$.recording_id')
             FROM ready JOIN cached_entities r ON r.kind='recording_redirect' AND r.entity_id=ready.id
             WHERE json_type(r.payload,'$.recording_id')='text'
         )
         SELECT r.entity_id, json_extract(r.payload,'$.release')
         FROM cached_entities r WHERE r.kind='release' AND r.entity_id > ?2
           AND json_extract(r.payload,'$.release.type')='album'
           AND EXISTS(SELECT 1 FROM json_each(r.payload,'$.release.artists') credit
                      WHERE credit.type='object' AND json_extract(credit.value,'$.discovery_id')=?1)
           AND EXISTS(SELECT 1 FROM json_each(r.payload,'$.tracks') track JOIN ready
                      ON ready.id=CASE WHEN track.type='object' THEN json_extract(track.value,'$.recording_id') END)
         ORDER BY r.entity_id LIMIT ?3",
    )
    .bind(artist)
    .bind(after)
    .bind((LIMIT + 1) as i64)
    .fetch_all(db)
    .await
}

pub(super) async fn page(
    state: &AuthClient,
    session: &Session,
    artist: &str,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    if artist.is_empty() || artist.len() > 20 || !artist.bytes().all(|byte| byte.is_ascii_digit()) {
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
    let mut rows = albums(&mut db, artist, after)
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
        catalog_entity: None,
        device_snapshot: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn includes_partial_unliked_albums_but_not_other_artists_or_unavailable_albums() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE managed_audio (recording_id TEXT PRIMARY KEY);
             CREATE TABLE cached_entities (kind TEXT, entity_id TEXT, payload TEXT, PRIMARY KEY(kind, entity_id));
             INSERT INTO managed_audio VALUES ('old-track');
             INSERT INTO cached_entities VALUES ('recording_redirect','old-track','{\"recording_id\":\"ready\"}');
             INSERT INTO cached_entities VALUES ('save_album','no-download','{\"active\":true}');
             INSERT INTO cached_entities VALUES ('release','partial','{\"release\":{\"type\":\"album\",\"artists\":[{\"name\":\"Becko\",\"discovery_id\":\"123\"}]},\"tracks\":[{\"recording_id\":\"missing\"},{\"recording_id\":\"ready\"}]}');
             INSERT INTO cached_entities VALUES ('release','no-download','{\"release\":{\"type\":\"album\",\"artists\":[{\"name\":\"Becko\",\"discovery_id\":\"123\"}]},\"tracks\":[{\"recording_id\":\"missing\"}]}');
             INSERT INTO cached_entities VALUES ('release','namesake','{\"release\":{\"type\":\"album\",\"artists\":[{\"name\":\"Becko\",\"discovery_id\":\"456\"}]},\"tracks\":[{\"recording_id\":\"ready\"}]}');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let result = albums(&mut db, "123", "").await.unwrap();
        assert_eq!(
            result.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["partial"]
        );
        assert!(albums(&mut db, "123", "partial").await.unwrap().is_empty());
        sqlx::query("DELETE FROM managed_audio")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(albums(&mut db, "123", "").await.unwrap().is_empty());
    }
}
