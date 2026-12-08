use std::collections::HashMap;

use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, SqliteConnection};
use tauri::State;
use uuid::Uuid;

use super::{
    api::send_json_bounded, availability::FileState, endpoint,
    sync_snapshot::open_offline_database, AuthClient, AuthError, Session,
};

const CATALOG_RESPONSE_LIMIT: usize = 512 * 1024;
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
    Search {
        query: String,
        filter: Option<CatalogFilter>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogFilter {
    Recording,
    Artist,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Artist {
    id: Uuid,
    name: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Recording {
    id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    version_kind: String,
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    like: Option<LikeStatus>,
}

#[derive(Serialize, sqlx::FromRow)]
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
}

#[derive(Deserialize, Serialize)]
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
    #[serde(skip_deserializing)]
    cached: bool,
    #[serde(skip_deserializing, skip_serializing_if = "std::ops::Not::not")]
    likes_pending: bool,
}

#[tauri::command]
pub(crate) async fn catalog_page(
    state: State<'_, AuthClient>,
    view: CatalogView,
    cursor: Option<String>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    read_page(&state, view, cursor.as_deref()).await
}

async fn read_page(
    state: &AuthClient,
    view: CatalogView,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    if cursor.is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    if matches!(view, CatalogView::Liked) {
        let cursor = cursor
            .map(|cursor| {
                cursor
                    .strip_prefix(LOCAL_PREFIX)
                    .ok_or(AuthError::ValidationFailed)
            })
            .transpose()?;
        return cached_recordings(state, session, cursor, true).await;
    }
    let url = page_url(&session.origin, &view, cursor)?;
    if let Some(local) = cursor.and_then(|cursor| cursor.strip_prefix(LOCAL_PREFIX)) {
        if !matches!(view, CatalogView::Recent) {
            return Err(AuthError::ValidationFailed);
        }
        return cached_recordings(state, session, Some(local), false).await;
    }
    let result = match fetch_page(&state.http, &view, &url, &session.access).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => fetch_page(&state.http, &view, &url, &session.access).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    if matches!(
        result,
        Err(AuthError::AuthSessionExpired | AuthError::AuthForbidden)
    ) {
        session.revoke_offline(&state.data_root)?;
    }
    if matches!(view, CatalogView::Recent)
        && cursor.is_none()
        && result.as_ref().is_err_and(|error| error.is_unavailable())
    {
        return cached_recordings(state, session, None, false).await;
    }
    let mut page = result?;
    if page
        .items
        .iter()
        .any(|entry| matches!(entry, CatalogEntry::Recording { .. }))
    {
        if let Ok(mut database) = open_offline_database(state, session).await {
            // Catalog access remains available if the optional local projection cannot be read.
            let _ = attach_local_info(&mut database, session.device, &mut page.items).await;
        }
    }
    Ok(page)
}

async fn cached_recordings(
    state: &AuthClient,
    session: &Session,
    cursor: Option<&str>,
    liked: bool,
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
        .bind(PAGE_SIZE + 1)
        .bind(offset)
        .fetch_all(&mut *transaction)
        .await
        .map_err(storage_error)?;
    let next_cursor = (items.len() > PAGE_SIZE as usize)
        .then(|| format!("{LOCAL_PREFIX}{tag}:{}", offset + PAGE_SIZE));
    items.truncate(PAGE_SIZE as usize);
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
        cached: true,
        likes_pending,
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
            CatalogEntry::Artist { .. } => None,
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
    let mut states: HashMap<_, _> = sqlx::query_as::<_, Row>(sql)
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
    .fetch_all(database)
    .await?;
    let mut reports = HashMap::<_, Vec<_>>::new();
    for (recording, payload) in rows {
        let report = serde_json::from_str::<DeviceReport>(&payload)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        reports.entry(recording).or_default().push(report);
    }
    for entry in items {
        if let CatalogEntry::Recording {
            recording,
            device_reports,
        } = entry
        {
            let id = recording.id.to_string();
            recording.like = states.remove(&id);
            *device_reports = reports.remove(&id).unwrap_or_default();
        }
    }
    Ok(())
}

fn page_url(base: &Url, view: &CatalogView, cursor: Option<&str>) -> Result<Url, AuthError> {
    let mut url = match view {
        CatalogView::Recent => endpoint(base, "v1/catalog/recordings")?,
        CatalogView::Liked => return Err(AuthError::ValidationFailed),
        CatalogView::Search { query, filter } => {
            let query = query.trim();
            if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
                return Err(AuthError::ValidationFailed);
            }
            let mut url = endpoint(base, "v1/catalog/search")?;
            url.query_pairs_mut().append_pair("q", query);
            if let Some(filter) = filter {
                let kind = match filter {
                    CatalogFilter::Recording => "recording",
                    CatalogFilter::Artist => "artist",
                };
                url.query_pairs_mut().append_pair("kind", kind);
            }
            url
        }
    };
    url.query_pairs_mut()
        .append_pair("limit", &PAGE_SIZE.to_string());
    if let Some(cursor) = cursor {
        url.query_pairs_mut().append_pair("cursor", cursor);
    }
    Ok(url)
}

async fn fetch_page(
    http: &Client,
    view: &CatalogView,
    url: &Url,
    access: &str,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let request = http.get(url.clone()).bearer_auth(access);
    match view {
        CatalogView::Recent => {
            let page: CatalogPage<Recording> =
                send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await?;
            Ok(CatalogPage {
                items: page.items.into_iter().map(CatalogEntry::from).collect(),
                next_cursor: page.next_cursor,
                cached: false,
                likes_pending: false,
            })
        }
        CatalogView::Liked => Err(AuthError::ValidationFailed),
        CatalogView::Search { .. } => send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_and_liked_recordings_use_the_verified_local_snapshot() {
        use crate::auth::{
            offline::tests::signed_grant,
            sync_snapshot::{open_database, profile_path},
            OfflineAccess, Role, Session, Status, User,
        };
        use std::{net::TcpListener, time::SystemTime};
        use zeroize::Zeroizing;

        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let state = AuthClient::new(directory.path().to_owned()).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin =
                Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            drop(listener);
            let mut session = Session {
                origin: origin.clone(),
                device: Uuid::new_v4(),
                access: Zeroizing::new(String::new()),
                refresh: Zeroizing::new(String::new()),
                pending_refresh: None,
                offline: None,
                user: User {
                    id: Uuid::new_v4(),
                    username: "test".into(),
                    role: Role::User,
                    status: Status::Active,
                    version: 1,
                },
            };
            let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
            let grant = signed_grant(session.user.id, session.device, now, now + 60, 1);
            session.offline =
                OfflineAccess::from_reply(None, Some(grant), session.user.id, session.device);
            let mut database =
                open_database(&profile_path(directory.path(), &origin, session.user.id))
                    .await
                    .unwrap();
            sqlx::query("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i < 10)
                         INSERT INTO cached_entities
                         SELECT 'recording', id, 1, json_object('id', id, 'title', 'Track ' || i,
                             'artists', json_array(), 'version_kind', 'original', 'added_at',
                             CASE WHEN i = 0 THEN '2026-01-01T00:00:00.001Z' ELSE '2026-01-01T00:00:00Z' END)
                         FROM (SELECT i, printf('00000000-0000-4000-8000-%012x', i) AS id FROM n)")
                .execute(&mut database).await.unwrap();
            sqlx::query(
                "INSERT INTO sync_state (scope, cursor, written_at) VALUES ('library', 'first', 0)",
            )
            .execute(&mut database)
            .await
            .unwrap();
            let [remote, another] = [Uuid::new_v4(), Uuid::new_v4()];
            let first_id = "00000000-0000-4000-8000-000000000000";
            for (device, recording, status, date) in [
                (
                    session.device,
                    first_id,
                    "available",
                    "2026-01-03T00:00:00Z",
                ),
                (remote, first_id, "missing", "2026-01-02T00:00:00Z"),
                (another, first_id, "available", "2026-01-01T00:00:00Z"),
                (
                    remote,
                    "00000000-0000-4000-8000-000000000001",
                    "removed",
                    "2026-01-03T00:00:00Z",
                ),
            ] {
                sqlx::query("INSERT INTO cached_entities VALUES ('availability', ?, 1, ?)")
                    .bind(format!("{device}/{recording}"))
                    .bind(
                        serde_json::json!({"device_id":device,"recording_id":recording,
                        "state":status,"updated_at":date})
                        .to_string(),
                    )
                    .execute(&mut database)
                    .await
                    .unwrap();
            }
            *state.session.lock().await = Some(session);

            let first = read_page(&state, CatalogView::Recent, None).await.unwrap();
            assert!(first.cached);
            assert!(
                matches!(&first.items[0], CatalogEntry::Recording { device_reports, .. } if device_reports.is_empty())
            );
            sqlx::query("UPDATE sync_state SET include_availability = 1")
                .execute(&mut database)
                .await
                .unwrap();
            let first = read_page(&state, CatalogView::Recent, None).await.unwrap();
            let projection = serde_json::to_value(&first.items).unwrap();
            assert_eq!(
                projection[0]["device_reports"],
                serde_json::json!([
                    {"device_id":remote,"state":"missing","updated_at":"2026-01-02T00:00:00Z"},
                    {"device_id":another,"state":"available","updated_at":"2026-01-01T00:00:00Z"}
                ])
            );
            assert!(projection[1].get("device_reports").is_none());
            let titles = |page: CatalogPage<CatalogEntry>| {
                page.items
                    .into_iter()
                    .map(|entry| match entry {
                        CatalogEntry::Recording { recording, .. } => recording.title,
                        CatalogEntry::Artist { .. } => panic!("expected recording"),
                    })
                    .collect::<Vec<_>>()
            };
            let cursor = first.next_cursor.clone().unwrap();
            assert_eq!(
                titles(first),
                [0, 10, 9, 8, 7, 6, 5, 4, 3, 2].map(|i| format!("Track {i}"))
            );
            let last = read_page(&state, CatalogView::Recent, Some(&cursor))
                .await
                .unwrap();
            assert!(last.next_cursor.is_none());
            assert_eq!(titles(last), ["Track 1"]);
            assert_eq!(
                read_page(&state, CatalogView::Liked, None).await.err(),
                Some(AuthError::ServerUnreachable)
            );
            sqlx::raw_sql(
                "UPDATE sync_state SET include_likes = 1;
                 INSERT INTO cached_entities VALUES
                     ('recording', '00000000-0000-4000-8000-00000000000b', 1,
                      '{\"id\":\"00000000-0000-4000-8000-00000000000b\",\"title\":\"Track 11\",\"artists\":[],\"version_kind\":\"original\"}'),
                     ('recording_redirect', '00000000-0000-4000-8000-00000000000c', 1,
                      '{\"recording_id\":\"00000000-0000-4000-8000-000000000001\"}');
                 INSERT INTO cached_entities
                 SELECT 'like', entity_id, 1, json_object('active',
                        entity_id != '00000000-0000-4000-8000-000000000000',
                        'changed_at', '2026-01-01T00:00:00Z')
                 FROM cached_entities WHERE kind = 'recording';
                 INSERT INTO cached_entities VALUES ('like', '00000000-0000-4000-8000-00000000000c', 1,
                     '{\"active\":true,\"changed_at\":\"2026-01-01T00:00:00.001Z\"}');",
            ).execute(&mut database).await.unwrap();
            let liked = read_page(&state, CatalogView::Liked, None).await.unwrap();
            assert!(liked.cached);
            assert!(
                matches!(&liked.items[0], CatalogEntry::Recording { recording, .. }
                if matches!(&recording.like, Some(status) if status.active && !status.pending && !status.conflict))
            );
            let liked_cursor = liked.next_cursor.clone().unwrap();
            assert_eq!(
                titles(liked),
                [1, 11, 10, 9, 8, 7, 6, 5, 4, 3].map(|i| format!("Track {i}"))
            );
            let page = read_page(&state, CatalogView::Liked, Some(&liked_cursor))
                .await
                .unwrap();
            assert!(page.next_cursor.is_none());
            assert_eq!(titles(page), ["Track 2"]);
            let recording = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
            let operation = Uuid::new_v4();
            for _ in 0..2 {
                crate::auth::likes::enqueue(&mut database, recording, operation, false)
                    .await
                    .unwrap();
            }
            let edits: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = 'like'")
                .fetch_one(&mut database)
                .await
                .unwrap();
            assert_eq!(edits, 1);
            let pending = read_page(&state, CatalogView::Liked, None).await.unwrap();
            assert!(pending.likes_pending);
            assert!(pending.next_cursor.is_none());
            assert_eq!(
                titles(pending),
                (2..=11)
                    .rev()
                    .map(|i| format!("Track {i}"))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                read_page(&state, CatalogView::Liked, Some(&liked_cursor))
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            sqlx::query("DELETE FROM outbox WHERE op_id = ?")
                .bind(operation.to_string())
                .execute(&mut database)
                .await
                .unwrap();
            assert_eq!(
                read_page(&state, CatalogView::Liked, Some(&cursor))
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            let search = CatalogView::Search {
                query: "Track".into(),
                filter: None,
            };
            assert_eq!(
                read_page(&state, search, Some(&cursor)).await.err(),
                Some(AuthError::ValidationFailed)
            );
            sqlx::raw_sql(
                "UPDATE sync_state SET cursor = 'second';
                 UPDATE cached_entities SET payload = '{\"active\":false,\"changed_at\":\"2026-01-02T00:00:00Z\"}'
                     WHERE kind = 'like' AND entity_id = '00000000-0000-4000-8000-000000000001';",
            )
                .execute(&mut database)
                .await
                .unwrap();
            assert_eq!(
                read_page(&state, CatalogView::Recent, Some(&cursor))
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            assert_eq!(
                read_page(&state, CatalogView::Liked, Some(&liked_cursor))
                    .await
                    .err(),
                Some(AuthError::SyncConflict)
            );
            let updated = read_page(&state, CatalogView::Liked, None).await.unwrap();
            assert!(updated.next_cursor.is_none());
            assert_eq!(
                titles(updated),
                (2..=11)
                    .rev()
                    .map(|i| format!("Track {i}"))
                    .collect::<Vec<_>>()
            );
            // ADR-16: an expired grant does not end the local session.
            // The grant remains valid regardless of `exp` elapsed time.
            {
                let mut current = state.session.lock().await;
                let session = current.as_mut().unwrap();
                let expired = signed_grant(session.user.id, session.device, now - 60, now - 1, 1);
                session.offline =
                    OfflineAccess::from_reply(None, Some(expired), session.user.id, session.device);
            }
            // The expired grant still allows access; the access token is empty
            // so fetch_page fails, but cached_recordings is returned (the
            // local snapshot remains available).
            assert!(read_page(&state, CatalogView::Recent, None).await.is_ok());
            assert!(read_page(&state, CatalogView::Liked, None).await.is_ok());
        });
    }

    #[test]
    fn keeps_search_terms_and_cursors_inside_their_query_parameters() {
        let base = Url::parse("https://server.example.test/library/").unwrap();
        let view = CatalogView::Search {
            query: "Луна & kind=recording#".to_owned(),
            filter: Some(CatalogFilter::Artist),
        };
        let url = page_url(&base, &view, Some("cursor&limit=250")).unwrap();
        assert_eq!(url.path(), "/library/v1/catalog/search");
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            [
                ("q".into(), "Луна & kind=recording#".into()),
                ("kind".into(), "artist".into()),
                ("limit".into(), "10".into()),
                ("cursor".into(), "cursor&limit=250".into())
            ]
        );
    }
}
