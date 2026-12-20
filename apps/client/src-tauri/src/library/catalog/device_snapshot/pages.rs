use std::collections::HashSet;

use meowwave_native_music::catalog_snapshot::{
    browse::{self, BrowseError, EntityKind, ExactSeed, SeedHit},
    valid_external_id, valid_isrc, Snapshot,
};
use uuid::Uuid;

use super::{snapshot_error, Config};
use crate::library::catalog::{
    attach_local_info, open_offline_database, AuthClient, AuthError, CatalogEntry, CatalogFilter,
    CatalogPage, CatalogView, Recording, Session, PAGE_SIZE,
};

pub(in crate::library::catalog) const CURSOR_PREFIX: &str = "device-catalog:";
const MAX_OFFSET: i64 = 384;

pub(in crate::library::catalog) async fn page(
    state: &AuthClient,
    session: &Session,
    view: &CatalogView,
    cursor: Option<&str>,
) -> Result<Option<CatalogPage<CatalogEntry>>, AuthError> {
    if !matches!(
        view,
        CatalogView::LocalEntity { .. }
            | CatalogView::Search {
                seed: Some(true),
                ..
            }
    ) {
        return Ok(None);
    }
    if !session.can_read_offline() {
        return Ok(None);
    }
    let Some(selected) = Config::read(&state.data_root)?.current else {
        return if cursor.is_some() {
            Err(AuthError::CursorExpired)
        } else {
            Ok(None)
        };
    };
    let mut snapshot = Snapshot::open_file(&selected.path, Some(&selected.id))
        .await
        .map_err(snapshot_error)?;
    let scope = match view {
        CatalogView::LocalEntity { scope, id } => {
            serde_json::json!(["entity", kind(*scope).name(), id])
        }
        CatalogView::Search { query, filter, .. } => {
            serde_json::json!(["search", query, filter.map(|value| kind(value).name())])
        }
        _ => unreachable!(),
    };
    let seed = serde_json::json!([
        "device-snapshot-v1",
        session.origin.as_str(),
        session.user.id,
        session.device,
        snapshot.id,
        selected.revision,
        scope
    ]);
    let tag = Uuid::new_v5(&Uuid::NAMESPACE_URL, seed.to_string().as_bytes());
    let (after, canonical_cursor) = cursor
        .map(|cursor| decode_cursor(cursor, tag))
        .transpose()?
        .unwrap_or((Some(0), None));
    let mut profile_items = Vec::new();
    let mut profile_next = None;
    let (entity, hits, next) = match view {
        CatalogView::Search { query, filter, .. } => {
            if cursor.is_none() || canonical_cursor.is_some() {
                match super::super::local_search::page(state, session, view, canonical_cursor).await
                {
                    Ok(page) => {
                        profile_items = page.items;
                        profile_next = page.next_cursor;
                    }
                    Err(error) if canonical_cursor.is_some() => return Err(error),
                    Err(_) => {} // A verified offline grant can browse the seed before any profile sync.
                }
            }
            let search = super::super::local_search::search_terms(query)
                .ok_or(AuthError::ValidationFailed)?;
            let trimmed = query.trim();
            let isrc = trimmed.to_ascii_uppercase();
            let exact = if valid_external_id(trimmed) {
                Some(ExactSeed::External(trimmed))
            } else if valid_isrc(&isrc) {
                Some(ExactSeed::Isrc(&isrc))
            } else {
                None
            };
            let (items, next) = if let Some(offset) = after {
                if !(0..MAX_OFFSET).contains(&offset) {
                    return Err(AuthError::ValidationFailed);
                }
                let rows = browse::search(&mut snapshot.db, filter.map(kind), &search, exact)
                    .await
                    .map_err(|_| AuthError::CatalogSnapshotInvalid)?;
                let end = offset + PAGE_SIZE;
                let next = ((rows.len() as i64) > end).then_some(end);
                (
                    rows.into_iter()
                        .skip(offset as usize)
                        .take(PAGE_SIZE as usize)
                        .collect(),
                    next,
                )
            } else {
                (Vec::new(), None)
            };
            (None, items, next)
        }
        CatalogView::LocalEntity { scope, id } => {
            if !valid_external_id(id)
                || (matches!(scope, CatalogFilter::Recording) && cursor.is_some())
            {
                return Err(AuthError::ValidationFailed);
            }
            let (entity, mut rows) = match browse::read_page(
                &mut snapshot.db,
                kind(*scope),
                id,
                after,
                PAGE_SIZE as u16,
            )
            .await
            {
                Ok(page) => page,
                Err(BrowseError::Missing) if cursor.is_none() => return Ok(None),
                Err(BrowseError::Missing) => return Err(AuthError::CursorExpired),
                Err(_) => return Err(AuthError::CatalogSnapshotInvalid),
            };
            let has_more = rows.len() > PAGE_SIZE as usize;
            rows.truncate(PAGE_SIZE as usize);
            let next = if has_more {
                rows.last().map(|row| row.id)
            } else {
                None
            };
            let mut hits = Vec::new();
            if matches!(scope, CatalogFilter::Artist) {
                let mut seen = HashSet::new();
                hits.extend(
                    rows.iter()
                        .filter_map(browse::Member::album_card)
                        .filter(|entry| seen.insert(entry.external_id.clone())),
                );
            }
            hits.extend(rows.into_iter().filter_map(browse::Member::hit));
            (Some(entity), hits, next)
        }
        _ => unreachable!(),
    };
    let mut seen = HashSet::new();
    profile_items.extend(with_known_recordings(state, session, hits).await);
    profile_items.retain(|entry| match entry {
        CatalogEntry::Recording { recording, .. } => seen.insert(recording.id),
        _ => true,
    });
    let next_cursor = (next.is_some() || profile_next.is_some()).then(|| {
        format!(
            "{CURSOR_PREFIX}{tag}:{}:{}",
            next.map_or_else(|| "-".into(), |value| value.to_string()),
            profile_next.as_deref().unwrap_or("-")
        )
    });
    Ok(Some(CatalogPage {
        items: profile_items,
        next_cursor,
        release: None,
        cached: true,
        likes_pending: false,
        snapshot_status: Some("ready".into()),
        suggested_query: None,
        catalog_entity: entity,
        device_snapshot: true,
    }))
}

fn decode_cursor(cursor: &str, tag: Uuid) -> Result<(Option<i64>, Option<&str>), AuthError> {
    let mut parts = cursor
        .strip_prefix(CURSOR_PREFIX)
        .ok_or(AuthError::ValidationFailed)?
        .splitn(3, ':');
    let version = parts.next().ok_or(AuthError::ValidationFailed)?;
    let offset = parts.next().ok_or(AuthError::ValidationFailed)?;
    let profile = parts.next().ok_or(AuthError::ValidationFailed)?;
    if Uuid::parse_str(version).ok() != Some(tag) {
        return Err(AuthError::CursorExpired);
    }
    let offset = if offset == "-" {
        None
    } else {
        Some(
            offset
                .parse::<i64>()
                .ok()
                .filter(|value| *value > 0)
                .ok_or(AuthError::ValidationFailed)?,
        )
    };
    Ok((offset, (profile != "-").then_some(profile)))
}

fn kind(filter: CatalogFilter) -> EntityKind {
    match filter {
        CatalogFilter::Recording => EntityKind::Recording,
        CatalogFilter::Artist => EntityKind::Artist,
        CatalogFilter::Release => EntityKind::Release,
    }
}

async fn with_known_recordings(
    state: &AuthClient,
    session: &Session,
    hits: Vec<SeedHit>,
) -> Vec<CatalogEntry> {
    let mut items = hits
        .into_iter()
        .map(|entry| CatalogEntry::CatalogOnly { entry })
        .collect::<Vec<_>>();
    // Mapping comes only from a confirmed server resolution in this profile. Never match by title.
    let ids = items
        .iter()
        .filter_map(|item| match item {
            CatalogEntry::CatalogOnly { entry } if entry.entity == "recording" => {
                Some(&entry.external_id)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return items;
    }
    let Ok(mut db) = open_offline_database(state, session).await else {
        return items;
    };
    let rows = sqlx::query_as::<_, (String, String)>(
        "WITH RECURSIVE chain(external_id, id) AS (
           SELECT external_id, recording_id FROM offline_catalog_links WHERE external_id IN (SELECT value FROM json_each(?))
           UNION SELECT chain.external_id, json_extract(d.payload,'$.recording_id')
           FROM chain JOIN cached_entities d ON d.kind='recording_redirect' AND d.entity_id=chain.id LIMIT 640
         ) SELECT chain.external_id,r.payload FROM chain JOIN cached_entities r ON r.kind='recording' AND r.entity_id=chain.id
         WHERE NOT EXISTS(SELECT 1 FROM cached_entities d WHERE d.kind='recording_redirect' AND d.entity_id=chain.id)",
    ).bind(serde_json::json!(ids).to_string()).fetch_all(&mut db).await;
    let Ok(rows) = rows else {
        return items;
    };
    let records: std::collections::HashMap<_, _> = rows
        .into_iter()
        .filter_map(|(id, payload)| {
            serde_json::from_str::<Recording>(&payload)
                .ok()
                .map(|recording| (id, recording))
        })
        .collect();
    for item in &mut items {
        if let CatalogEntry::CatalogOnly { entry } = item {
            if entry.entity == "recording" {
                if let Some(recording) = records.get(&entry.external_id) {
                    *item = recording.clone().into();
                }
            }
        }
    }
    let _ = attach_local_info(&mut db, session.device, &mut items).await;
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_requires_exact_profile_view_and_generation_tag() {
        let tag = Uuid::new_v4();
        let cursor = format!("{CURSOR_PREFIX}{tag}:20:-");
        assert_eq!(decode_cursor(&cursor, tag), Ok((Some(20), None)));
        assert_eq!(
            decode_cursor(&cursor, Uuid::new_v4()),
            Err(AuthError::CursorExpired)
        );
        assert_eq!(
            decode_cursor(&format!("{CURSOR_PREFIX}{tag}:-1:-"), tag),
            Err(AuthError::ValidationFailed)
        );
    }
}
