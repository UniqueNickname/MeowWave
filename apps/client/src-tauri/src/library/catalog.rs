use reqwest::Url;
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection};
use tauri::State;
use uuid::Uuid;

use fetch_page::{fetch_page, page_url};
use page_read::read_page_cancellable;

use super::{
    availability::FileState, endpoint, profile_db::open_offline_database, AuthClient, AuthError,
    Session,
};

pub(crate) mod album_admin;
pub(crate) mod artist_admin;
pub(crate) mod artwork;
pub(crate) mod device_snapshot;
pub(crate) mod discovery_albums;
pub(crate) mod display_metadata;
pub(crate) mod external;
mod fetch_page;
#[cfg(windows)]
pub(crate) mod file_import;
pub(crate) mod followed_artists;
mod local_search;
pub(crate) mod metadata;
#[cfg(windows)]
pub(crate) mod observations;
mod offline_artist_albums;
mod page_read;
#[cfg(windows)]
pub(crate) mod prefetched_sources;
pub(crate) mod projection;
pub(crate) mod recording_admin;
pub(crate) mod release_equivalences;
mod release_pages;
mod release_projection;
pub(crate) mod release_visibility;
pub(crate) mod resolve_local;
pub(crate) mod saved_albums;
#[cfg(windows)]
pub(crate) mod storage;
#[cfg(windows)]
pub(crate) mod verified_sources;

const PAGE_SIZE: i64 = 10;
const LOCAL_PREFIX: &str = "catalog-cache:";
macro_rules! ranked_likes {
    ($select:literal) => {
        concat!("WITH RECURSIVE linked(source, id, active, changed_at, local_seq) AS (
    SELECT entity_id, entity_id, json_extract(payload, '$.active'),
           unixepoch(json_extract(payload, '$.changed_at'), 'subsec'), 0
    FROM cached_entities WHERE kind = 'like'
    UNION
    SELECT entity_id, entity_id, active, NULL, local_seq FROM pending_likes
    UNION
    SELECT linked.source, json_extract(redirect.payload, '$.recording_id'),
           linked.active, linked.changed_at, linked.local_seq
    FROM linked JOIN cached_entities redirect ON redirect.kind = 'recording_redirect'
         AND redirect.entity_id = linked.id
 ), ranked AS (
    SELECT linked.id, linked.active, linked.changed_at, linked.local_seq,
           row_number() OVER (PARTITION BY linked.id
               ORDER BY linked.local_seq DESC, linked.changed_at DESC, (linked.source = linked.id) DESC, linked.source DESC) AS priority
    FROM linked
 ) ", $select)
    };
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CatalogView {
    Recent,
    Liked,
    SavedAlbums,
    OfflineArtistAlbums {
        id: String,
    },
    Artist {
        id: Uuid,
    },
    Release {
        id: Uuid,
    },
    LocalEntity {
        scope: CatalogFilter,
        id: String,
    },
    Search {
        query: String,
        filter: Option<CatalogFilter>,
        seed: Option<bool>,
    },
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogFilter {
    Recording,
    Artist,
    Release,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Artist {
    id: Uuid,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Recording {
    id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    version_kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    disc: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metadata: Option<serde_json::Value>,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    like: Option<LikeStatus>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Release {
    id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_id: Option<Uuid>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_artwork: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    saved_at: Option<String>,
}

#[derive(Clone, Serialize, sqlx::FromRow)]
struct LikeStatus {
    active: bool,
    pending: bool,
    conflict: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CatalogEntry {
    Recording {
        recording: Recording,
        #[serde(skip_deserializing, skip_serializing_if = "Vec::is_empty")]
        device_reports: Vec<DeviceReport>,
    },
    Artist {
        artist: Artist,
    },
    Release {
        release: Release,
    },
    CatalogOnly {
        entry: resolve_local::SeedHit,
    },
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct DeviceReport {
    device_id: Uuid,
    state: FileState,
    updated_at: String,
}

impl From<Recording> for CatalogEntry {
    fn from(recording: Recording) -> Self {
        Self::Recording {
            recording,
            device_reports: Vec::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct CatalogPage<T> {
    items: Vec<T>,
    next_cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    release: Option<Release>,
    #[serde(skip_deserializing)]
    cached: bool,
    #[serde(skip_deserializing, skip_serializing_if = "std::ops::Not::not")]
    likes_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    snapshot_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suggested_query: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_entity: Option<resolve_local::SeedHit>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    device_snapshot: bool,
}

#[tauri::command]
pub(crate) async fn catalog_page(
    state: State<'_, AuthClient>,
    view: CatalogView,
    cursor: Option<String>,
    local_only: Option<bool>,
    request_id: Option<Uuid>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let ticket = state.collection_reads.start(request_id)?;
    if let CatalogView::OfflineArtistAlbums { id } = &view {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        ticket.check()?;
        let page = offline_artist_albums::page(&state, session, id, cursor.as_deref()).await?;
        ticket.check()?;
        return Ok(page);
    }
    let device_cursor = cursor
        .as_deref()
        .is_some_and(|value| value.starts_with(device_snapshot::CURSOR_PREFIX));
    if device_cursor || (local_only == Some(true) && cursor.is_none()) {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        let result = device_snapshot::page(&state, session, &view, cursor.as_deref()).await;
        ticket.check()?;
        match result {
            Ok(Some(page))
                if page.catalog_entity.is_some() || !page.items.is_empty() || device_cursor =>
            {
                return Ok(page)
            }
            Err(_) if device_cursor => return Err(AuthError::CursorExpired),
            _ => {} // An optional/broken/missing snapshot does not replace the profile cache.
        }
    }
    if local_only == Some(true) && matches!(view, CatalogView::SavedAlbums) {
        return read_page_cancellable(&state, view, cursor.as_deref(), &ticket).await;
    }
    if local_only == Some(true) && matches!(view, CatalogView::Search { .. }) {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        ticket.check()?;
        let page = local_search::page(&state, session, &view, cursor.as_deref()).await?;
        ticket.check()?;
        return Ok(page);
    }
    if local_only == Some(true) {
        return release_pages::local_page(&state, &view, cursor.as_deref()).await;
    }
    if matches!(view, CatalogView::Liked) && cursor.is_none() {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        return cached_recordings(&state, session, None, true, true).await;
    }
    read_page_cancellable(&state, view, cursor.as_deref(), &ticket).await
}

async fn cached_recordings(
    state: &AuthClient,
    session: &Session,
    cursor: Option<&str>,
    liked: bool,
    complete: bool,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let mut database = open_offline_database(state, session).await?;
    let storage_error = |_| AuthError::SyncStorageUnavailable;
    let mut transaction = database.begin().await.map_err(storage_error)?;
    let snapshot: String = sqlx::query_scalar(
        "SELECT cursor FROM sync_state WHERE scope = 'library' AND (NOT ? OR include_likes = 1)",
    )
    .bind(liked)
    .fetch_optional(&mut *transaction)
    .await
    .map_err(storage_error)?
    .ok_or(AuthError::ServerUnreachable)?;
    let view = if liked { "liked" } else { "recent" };
    let mut tag = format!(
        "{view}\0{}\0{}\0{snapshot}",
        session.origin, session.user.id
    );
    let likes_pending = if liked {
        let edits: Vec<i64> =
            sqlx::query_scalar("SELECT local_seq FROM pending_likes ORDER BY local_seq")
                .fetch_all(&mut *transaction)
                .await
                .map_err(storage_error)?;
        tag.push_str(&format!("\0{edits:?}"));
        !edits.is_empty()
    } else {
        false
    };
    let tag = Uuid::new_v5(&Uuid::NAMESPACE_URL, tag.as_bytes());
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
    let sql = if liked {
        ranked_likes!(
            "SELECT recording.payload FROM ranked JOIN cached_entities recording
              ON recording.kind = 'recording' AND recording.entity_id = ranked.id
         WHERE priority = 1 AND active = 1 ORDER BY local_seq DESC, changed_at DESC, ranked.id DESC
         LIMIT ? OFFSET ?"
        )
    } else {
        "SELECT payload FROM cached_entities WHERE kind = 'recording'
         ORDER BY unixepoch(json_extract(payload, '$.added_at'), 'subsec') DESC, entity_id DESC
         LIMIT ? OFFSET ?"
    };
    let mut items = sqlx::query_scalar::<_, String>(sql)
        .bind(if complete { -1 } else { PAGE_SIZE + 1 })
        .bind(offset)
        .fetch_all(&mut *transaction)
        .await
        .map_err(storage_error)?;
    let next_cursor = (!complete && items.len() > PAGE_SIZE as usize)
        .then(|| format!("{LOCAL_PREFIX}{tag}:{}", offset + PAGE_SIZE));
    if !complete {
        items.truncate(PAGE_SIZE as usize);
    }
    let mut items: Vec<_> = items
        .into_iter()
        .map(|payload| {
            serde_json::from_str::<Recording>(&payload)
                .map(CatalogEntry::from)
                .map_err(|_| AuthError::SyncStorageUnavailable)
        })
        .collect::<Result<_, _>>()?;
    attach_local_info(&mut transaction, session.device, &mut items)
        .await
        .map_err(storage_error)?;
    Ok(CatalogPage {
        items,
        next_cursor,
        release: None,
        cached: true,
        likes_pending,
        snapshot_status: None,
        suggested_query: None,
        catalog_entity: None,
        device_snapshot: false,
    })
}

async fn attach_local_info(
    database: &mut SqliteConnection,
    device: Uuid,
    items: &mut [CatalogEntry],
) -> Result<(), sqlx::Error> {
    let ids = items
        .iter()
        .filter_map(|entry| match entry {
            CatalogEntry::Recording { recording, .. } => Some(recording.id),
            CatalogEntry::Artist { .. }
            | CatalogEntry::Release { .. }
            | CatalogEntry::CatalogOnly { .. } => None,
        })
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return Ok(());
    }
    let ids = serde_json::json!(ids).to_string();
    #[derive(sqlx::FromRow)]
    struct Row {
        id: String,
        #[sqlx(flatten)]
        status: LikeStatus,
    }
    let sql = ranked_likes!("SELECT recording.entity_id AS id, coalesce(ranked.active, 0) AS active,
               coalesce(ranked.local_seq > 0, 0) AS pending,
               EXISTS(SELECT 1 FROM outbox WHERE kind = 'like' AND entity_id = recording.entity_id
                      AND state = 'conflict') AS conflict
        FROM cached_entities recording LEFT JOIN ranked ON ranked.id = recording.entity_id AND ranked.priority = 1
        WHERE recording.kind = 'recording' AND recording.entity_id IN (SELECT value FROM json_each(?))
          AND EXISTS(SELECT 1 FROM sync_state WHERE scope = 'library' AND include_likes = 1)");
    let states: HashMap<_, _> = sqlx::query_as::<_, Row>(sql)
        .bind(&ids)
        .fetch_all(&mut *database)
        .await?
        .into_iter()
        .map(|row| (row.id, row.status))
        .collect();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT json_extract(payload, '$.recording_id'), payload FROM cached_entities
         WHERE kind = 'availability'
           AND json_extract(payload, '$.recording_id') IN (SELECT value FROM json_each(?))
           AND json_extract(payload, '$.device_id') <> ?
           AND EXISTS(SELECT 1 FROM sync_state WHERE scope = 'library' AND include_availability = 1)
         ORDER BY unixepoch(json_extract(payload, '$.updated_at'), 'subsec') DESC, entity_id",
    )
    .bind(ids)
    .bind(device.to_string())
    .fetch_all(&mut *database)
    .await?;
    let mut reports = HashMap::<_, Vec<_>>::new();
    for (recording, payload) in rows {
        let report = serde_json::from_str::<DeviceReport>(&payload)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        reports.entry(recording).or_default().push(report);
    }
    projection::attach(database, device, items).await?;
    for entry in items {
        if let CatalogEntry::Recording {
            recording,
            device_reports,
        } = entry
        {
            let id = recording.id.to_string();
            recording.like = states.get(&id).cloned();
            *device_reports = reports.get(&id).cloned().unwrap_or_default();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
