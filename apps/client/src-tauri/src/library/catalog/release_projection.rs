use super::*;

const PREFIX: &str = "release-cache:";

pub(super) async fn read(
    state: &AuthClient,
    session: &Session,
    view: &CatalogView,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let (kind, id) = match view {
        CatalogView::Artist { id } => ("artist", id),
        CatalogView::Release { id } => ("release", id),
        _ => return Err(AuthError::ValidationFailed),
    };
    let storage_error = |_| AuthError::SyncStorageUnavailable;
    let mut db = open_offline_database(state, session).await?;
    let mut tx = db.begin().await.map_err(storage_error)?;
    let snapshot: String = sqlx::query_scalar(
        "SELECT cursor FROM sync_state WHERE scope = 'library' AND include_releases = 1",
    )
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::ServerUnreachable)?;
    let tag = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!(
            "{kind}/{id}/{}\0{}\0{snapshot}",
            session.origin, session.user.id
        )
        .as_bytes(),
    );
    let offset = if let Some(cursor) = cursor {
        let (version, offset) = cursor.split_once(':').ok_or(AuthError::ValidationFailed)?;
        if Uuid::parse_str(version).ok() != Some(tag) {
            return Err(AuthError::SyncConflict);
        }
        offset
            .parse::<i64>()
            .ok()
            .filter(|offset| *offset > 0)
            .ok_or(AuthError::ValidationFailed)?
    } else {
        0
    };
    let release = if kind == "release" && cursor.is_none() {
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT json_extract(payload,'$.release') FROM cached_entities
             WHERE kind='release' AND entity_id=?",
        )
        .bind(id.to_string())
        .fetch_optional(&mut *tx)
        .await
        .map_err(storage_error)?
        .flatten();
        payload
            .as_deref()
            .map(serde_json::from_str::<Release>)
            .transpose()
            .map_err(|_| AuthError::SyncStorageUnavailable)?
    } else {
        None
    };
    let sql = if kind == "artist" {
        "SELECT json_extract(payload, '$.release') FROM cached_entities r
         WHERE kind = 'release' AND (
           EXISTS (SELECT 1 FROM json_each(r.payload, '$.release.artists') a
                   WHERE json_extract(a.value, '$.id') = ?1)
           OR EXISTS (SELECT 1 FROM json_each(r.payload, '$.tracks') t
                JOIN cached_entities c ON c.kind = 'recording'
                  AND c.entity_id = json_extract(t.value, '$.recording_id')
                JOIN json_each(c.payload, '$.artists') a
                  ON json_extract(a.value, '$.id') = ?1)
         )
         ORDER BY json_extract(payload, '$.release.title'), entity_id LIMIT ?2 OFFSET ?3"
    } else {
        "WITH RECURSIVE placements(disc, position, id, number) AS (
           SELECT json_extract(t.value,'$.disc'), json_extract(t.value,'$.position'),
                  json_extract(t.value,'$.recording_id'), json_extract(t.value,'$.number')
           FROM cached_entities r, json_each(r.payload, '$.tracks') t
           WHERE r.kind='release' AND r.entity_id=?1
           UNION
           SELECT p.disc,p.position,json_extract(c.payload,'$.recording_id'),p.number
           FROM placements p JOIN cached_entities c
             ON c.kind='recording_redirect' AND c.entity_id=p.id
         )
         SELECT json_set(c.payload,'$.disc',p.disc,'$.position',p.position,'$.track_number',p.number)
         FROM placements p JOIN cached_entities c
           ON c.kind='recording' AND c.entity_id=p.id
         ORDER BY p.disc,p.position LIMIT ?2 OFFSET ?3"
    };
    let mut rows: Vec<String> = sqlx::query_scalar(sql)
        .bind(id.to_string())
        .bind(PAGE_SIZE + 1)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await
        .map_err(storage_error)?;
    let next_cursor =
        (rows.len() > PAGE_SIZE as usize).then(|| format!("{PREFIX}{tag}:{}", offset + PAGE_SIZE));
    rows.truncate(PAGE_SIZE as usize);
    let mut items = rows
        .into_iter()
        .map(|payload| {
            if kind == "artist" {
                serde_json::from_str::<Release>(&payload)
                    .map(|release| CatalogEntry::Release { release })
            } else {
                serde_json::from_str::<Recording>(&payload).map(CatalogEntry::from)
            }
            .map_err(|_| AuthError::SyncStorageUnavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    attach_local_info(&mut tx, session.device, &mut items)
        .await
        .map_err(storage_error)?;
    Ok(CatalogPage {
        items,
        next_cursor,
        release,
        cached: true,
        likes_pending: false,
        snapshot_status: None,
        suggested_query: None,
        catalog_entity: None,
        device_snapshot: false,
    })
}
