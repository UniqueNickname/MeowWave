use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::{Connection, SqliteConnection};
use tauri::State;

use super::playlists::outbox;
use super::{
    profile_db::{open_database, profile_path},
    projection_keys::upsert_key,
    AuthClient, AuthError, Url, Uuid,
};
use crate::auth::require_profile;
#[cfg(test)]
use crate::auth::{Session, Status};

mod pull;

const PATH: &str = "v1/sync/snapshots";
const PAGE_SIZE: usize = 50;
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const MAX_ROWS: u32 = 25_000;
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
#[derive(Deserialize)]
struct Snapshot {
    id: Uuid,
    snapshot_cursor: String,
}

#[derive(Deserialize)]
struct SnapshotPage {
    items: Vec<SnapshotRow>,
    next_page_cursor: Option<String>,
    has_more: bool,
}

#[derive(Deserialize)]
struct SnapshotRow {
    seq: u32,
    scope: String,
    kind: String,
    entity_id: Uuid,
    version: i64,
    action: String,
    payload: Map<String, Value>,
}

#[tauri::command]
pub(crate) async fn sync_snapshot(
    state: State<'_, AuthClient>,
    operation_id: Uuid,
) -> Result<(), AuthError> {
    let result = update(&state, operation_id).await;
    #[cfg(windows)]
    if result.is_ok() {
        use crate::profile_work::wake::Lane;
        state.wake.notice(Lane::Downloads);
    }
    result
}

#[cfg(windows)]
pub(crate) async fn flush_availability(
    state: &AuthClient,
    refresh: bool,
) -> Result<bool, AuthError> {
    let (profile, path, device) = {
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|s| s.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        (
            crate::auth::api::ReadProfile::new(session),
            profile_path(&state.data_root, &session.origin, session.user.id)?,
            session.device,
        )
    };
    let mut db = open_database(&path).await?;
    let pending: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM outbox p WHERE p.kind='availability' AND p.entity_id GLOB ? AND (
            (p.state='pending' AND NOT EXISTS(SELECT 1 FROM outbox c WHERE c.kind=p.kind AND c.entity_id=p.entity_id AND c.state='conflict'))
            OR (p.state='conflict' AND p.conflict_revision IS NULL AND json_type(p.payload,'$.download')='object')) )",
    )
    .bind(format!("{device}/*"))
    .fetch_one(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    let compare = refresh
        && sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM managed_audio)")
            .fetch_one(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
    drop(db);
    if !pending && !compare {
        return Ok(false);
    }
    // Serialize with the existing UI sync rather than racing its outbox replay.
    match update_for_profile(state, Uuid::new_v4(), Some(&profile)).await {
        Ok(()) => {
            state
                .wake
                .notice(crate::profile_work::wake::Lane::Downloads);
            Ok(true)
        }
        Err(AuthError::SyncConflict | AuthError::OutboxConflict) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn update(state: &AuthClient, operation_id: Uuid) -> Result<(), AuthError> {
    update_for_profile(state, operation_id, None).await
}

pub(super) async fn update_for_profile(
    state: &AuthClient,
    operation_id: Uuid,
    expected: Option<&crate::auth::api::ReadProfile>,
) -> Result<(), AuthError> {
    let _run = state
        .work
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let (origin, account) = {
        let current = state.lock_session().await;
        let session = current
            .as_ref()
            .filter(|session| expected.is_none_or(|p| p.matches(session)))
            .ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, &session.origin, session.user.id)?;
        (session.origin.clone(), session.user.id)
    };
    let path = profile_path(&state.data_root, &origin, account)?;
    let mut cache = Cache::open(&path).await?;
    let conflicted = outbox::replay(state, &mut cache.database, &origin, account).await?;
    let checkpoint: Option<(String, bool)> = sqlx::query_as(
        "SELECT cursor, include_likes AND include_availability AND include_releases FROM sync_state WHERE scope = 'library'",
    )
    .fetch_optional(&mut cache.database)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    // Keep recovery requests for different snapshot scopes on separate idempotency keys.
    let scoped_id = Uuid::new_v5(&operation_id, b"library/likes/availability/releases");
    let recovery_id = if let Some((cursor, current_scope)) = checkpoint {
        let recovery_id = Uuid::new_v5(&scoped_id, cursor.as_bytes());
        if current_scope {
            match pull::sync(state, &mut cache.database, &origin, account, cursor).await {
                Ok(()) => return replay_result(conflicted),
                Err(
                    AuthError::CursorExpired
                    | AuthError::SyncConflict
                    | AuthError::PlaylistNotFound,
                ) => {}
                Err(error) => return Err(error),
            }
        }
        recovery_id
    } else {
        scoped_id
    };
    let cursor = restore(state, &origin, account, recovery_id, &mut cache).await?;
    pull::sync(state, &mut cache.database, &origin, account, cursor).await?;
    replay_result(conflicted)
}

fn replay_result(conflicted: bool) -> Result<(), AuthError> {
    if conflicted {
        Err(AuthError::OutboxConflict)
    } else {
        Ok(())
    }
}

async fn restore(
    state: &AuthClient,
    origin: &Url,
    account: Uuid,
    operation_id: Uuid,
    cache: &mut Cache,
) -> Result<String, AuthError> {
    let snapshot: Snapshot = {
        let mut current = state.lock_session().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, origin, account)?;
        session
            .request_sync_json(state, PATH, RESPONSE_LIMIT, |mut url| {
                url.query_pairs_mut()
                    .append_pair("include_likes", "true")
                    .append_pair("include_availability", "true")
                    .append_pair("include_releases", "true");
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", operation_id.to_string())
            })
            .await?
    };
    if !valid_cursor(&snapshot.snapshot_cursor) {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut cursor: Option<String> = None;
    let page_path = format!("{PATH}/{}", snapshot.id);
    loop {
        let page: SnapshotPage = {
            let mut current = state.lock_session().await;
            let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
            require_profile(session, origin, account)?;
            session
                .request_sync_json(state, &page_path, RESPONSE_LIMIT, |mut url| {
                    url.query_pairs_mut()
                        .append_pair("limit", &PAGE_SIZE.to_string());
                    if let Some(cursor) = &cursor {
                        url.query_pairs_mut().append_pair("cursor", cursor);
                    }
                    state.http.get(url)
                })
                .await?
        };
        if page.items.len() > PAGE_SIZE
            || page.has_more != page.next_page_cursor.is_some()
            || page.next_page_cursor.as_ref().is_some_and(|next| {
                page.items.is_empty() || !valid_cursor(next) || cursor.as_ref() == Some(next)
            })
        {
            return Err(AuthError::UnexpectedResponse);
        }
        cache.stage(page.items).await?;
        cursor = page.next_page_cursor;
        if cursor.is_none() {
            break;
        }
    }
    let current = state.lock_session().await;
    require_profile(
        current.as_ref().ok_or(AuthError::AuthSessionExpired)?,
        origin,
        account,
    )?;
    cache.publish(&snapshot.snapshot_cursor).await?;
    Ok(snapshot.snapshot_cursor)
}

fn valid_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= 4096
        && cursor
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

struct Cache {
    database: SqliteConnection,
    seq: u32,
    bytes: usize,
}

impl Cache {
    async fn open(path: &Path) -> Result<Self, AuthError> {
        let mut database = open_database(path).await?;
        sqlx::query(
            "CREATE TEMP TABLE staged_entities (
            kind TEXT NOT NULL, entity_id TEXT NOT NULL, version INTEGER NOT NULL,
            payload TEXT NOT NULL, PRIMARY KEY (kind,entity_id)
        ) STRICT",
        )
        .execute(&mut database)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        Ok(Self {
            database,
            seq: 0,
            bytes: 0,
        })
    }

    async fn stage(&mut self, rows: Vec<SnapshotRow>) -> Result<(), AuthError> {
        let mut transaction = self
            .database
            .begin()
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let (mut seq, mut bytes) = (self.seq, self.bytes);
        for row in rows {
            seq += 1;
            if row.seq != seq
                || seq > MAX_ROWS
                || row.version < 1
                || row.action != "upsert"
                || !matches!(
                    (row.scope.as_str(), row.kind.as_str()),
                    ("catalog", "recording" | "recording_redirect" | "release")
                        | (
                            "personal",
                            "playlist"
                                | "playlist_item"
                                | "like"
                                | "availability"
                                | "save_album"
                                | "follow_artist"
                        )
                )
            {
                return Err(AuthError::UnexpectedResponse);
            }
            let key = upsert_key(&row.kind, row.entity_id, row.version, &row.payload)?;
            let payload =
                serde_json::to_string(&row.payload).map_err(|_| AuthError::UnexpectedResponse)?;
            bytes += payload.len();
            if bytes > MAX_PAYLOAD_BYTES {
                return Err(AuthError::UnexpectedResponse);
            }
            let inserted = sqlx::query(
                "INSERT INTO staged_entities VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING",
            )
            .bind(&row.kind)
            .bind(key)
            .bind(row.version)
            .bind(payload)
            .execute(&mut *transaction)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
            if inserted.rows_affected() != 1 {
                return Err(AuthError::UnexpectedResponse);
            }
        }
        transaction
            .commit()
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        (self.seq, self.bytes) = (seq, bytes);
        Ok(())
    }

    async fn publish(&mut self, cursor: &str) -> Result<(), AuthError> {
        let written_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .ok_or(AuthError::SyncStorageUnavailable)?;
        let mut transaction = self
            .database
            .begin()
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        sqlx::query("DELETE FROM cached_entities WHERE kind IN ('recording', 'recording_redirect', 'playlist', 'playlist_item', 'like', 'availability', 'release', 'save_album', 'follow_artist')")
            .execute(&mut *transaction).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
        sqlx::query(
            "INSERT INTO cached_entities (kind, entity_id, version, payload)
                     SELECT kind, entity_id, version, payload FROM staged_entities",
        )
        .execute(&mut *transaction)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        sqlx::query("INSERT INTO sync_state (scope, cursor, written_at, include_likes, include_availability, include_releases)
                     VALUES ('library', ?, ?, 1, 1, 1) ON CONFLICT (scope) DO UPDATE SET
                     cursor = excluded.cursor, written_at = excluded.written_at, include_likes = 1, include_availability = 1, include_releases = 1")
            .bind(cursor).bind(written_at)
            .execute(&mut *transaction).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
        outbox::prune_confirmed(&mut transaction).await?;
        transaction
            .commit()
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)
    }
}

#[cfg(test)]
mod tests;
