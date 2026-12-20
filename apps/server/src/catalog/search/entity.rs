//! Read-only, generation-scoped views over the optional immutable catalog.
use axum::extract::{rejection::PathRejection, Path};

use super::*;
use meowwave_native_music::catalog_snapshot::{
    browse::{self, BrowseError, EntityKind, Member},
    valid_external_id,
};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::catalog) struct EntityQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

pub(in crate::catalog) async fn read(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<EntityQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path((kind, id)) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let kind = match kind.as_str() {
        "artist" => EntityKind::Artist,
        "release" => EntityKind::Release,
        "recording" => EntityKind::Recording,
        _ => return Err(AuthFailure::Validation),
    };
    let limit = query.limit.unwrap_or(50);
    if !(1..=64).contains(&limit) || !valid_external_id(&id) {
        return Err(AuthFailure::Validation);
    }
    let user = {
        let mut db = catalog.database.acquire().await?;
        require_active(&mut *db, &headers).await?.user_id
    };
    let _permit = catalog.local_identity.search_permit()?;
    let mut snapshot = catalog
        .local_identity
        .open_snapshot()
        .await
        .ok_or(AuthFailure::Unavailable)?;
    let context =
        serde_json::json!(["catalog-entity/v1", user, snapshot.id, kind.name(), id]).to_string();
    let after: Option<i64> = query
        .cursor
        .map(|cursor| {
            if cursor.len() > 4096 || matches!(kind, EntityKind::Recording) {
                return Err(AuthFailure::Validation);
            }
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            let value = open_sealed(&catalog.cursor_cipher, &bytes, context.as_bytes())
                .map_err(|_| AuthFailure::CursorExpired)?;
            serde_json::from_value(value).map_err(|_| AuthFailure::Validation)
        })
        .transpose()?;
    let (entity, mut rows) = read_page(&mut snapshot.db, kind, &id, after, limit).await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?.id;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &catalog.cursor_cipher,
            &serde_json::json!(last),
            context.as_bytes(),
        )?))
    } else {
        None
    };
    let mut items = Vec::new();
    if matches!(kind, EntityKind::Artist) {
        let mut seen_albums = HashSet::new();
        items.extend(
            rows.iter()
                .filter_map(Member::album_card)
                .filter(|entry| seen_albums.insert(entry.external_id.clone()))
                .map(|entry| SearchItem::CatalogOnly { entry }),
        );
    }
    let members: Vec<_> = rows.into_iter().filter_map(Member::hit).collect();
    let mut db = catalog.database.begin().await?;
    let links = local::linked_hits(&mut db, &members).await?;
    let mut seen = HashSet::new();
    let hits: Vec<_> = members
        .iter()
        .filter_map(|hit| {
            links
                .get(&(hit.entity.clone(), hit.external_id.clone()))
                .cloned()
        })
        .filter(|hit| seen.insert(hit.entity_id.clone()))
        .collect();
    let loaded = load_items(&mut db, &hits).await?;
    db.commit().await?;
    let mut canonical: HashMap<_, _> = hits
        .into_iter()
        .zip(loaded)
        .map(|(hit, item)| (hit.entity_id, item))
        .collect();
    for entry in members {
        if let Some(hit) = links.get(&(entry.entity.clone(), entry.external_id.clone())) {
            if let Some(item) = canonical.remove(&hit.entity_id) {
                items.push(item);
            }
        } else {
            items.push(SearchItem::CatalogOnly { entry });
        }
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(SearchPage {
            items,
            has_more,
            next_cursor,
            snapshot_status: Some("ready"),
            suggested_query: None,
            catalog_entity: Some(entity),
        }),
    )
        .into_response())
}

async fn read_page(
    db: &mut SqliteConnection,
    kind: EntityKind,
    id: &str,
    after: Option<i64>,
    limit: u16,
) -> Result<(local::SeedHit, Vec<Member>), AuthFailure> {
    browse::read_page(db, kind, id, after, limit)
        .await
        .map_err(|error| match error {
            BrowseError::Missing => match kind {
                EntityKind::Artist => AuthFailure::ArtistNotFound,
                EntityKind::Release => AuthFailure::ReleaseNotFound,
                EntityKind::Recording => AuthFailure::TrackNotFound,
            },
            BrowseError::Database(error) => error.into(),
            BrowseError::Invalid => AuthFailure::Unavailable,
        })
}

#[cfg(test)]
mod tests;
