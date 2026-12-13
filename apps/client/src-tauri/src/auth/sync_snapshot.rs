use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use tauri::State;

use super::playlists::outbox;
use super::{AuthClient, AuthError, Session, Status, Url, Uuid};

mod migration_compat;
mod pull;
mod release_projection;

const PATH: &str = "v1/sync/snapshots";
const PAGE_SIZE: usize = 50;
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const MAX_ROWS: u32 = 25_000;
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!();
// run_direct does not serialize concurrent SQLite migration readers/writers.
// Background workers share this gate; never hold it for ordinary database work.
static MIGRATION_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) async fn open_database(path: &Path) -> Result<SqliteConnection, AuthError> {
    let parent = path.parent().ok_or(AuthError::SyncStorageUnavailable)?;
    std::fs::create_dir_all(parent).map_err(|error| {
        eprintln!("meowwave: profile directory creation failed: {error}");
        AuthError::SyncStorageUnavailable
    })?;
    // Existing profiles need only a read of the complete migration ledger.
    if let Some(database) = open_current(path).await {
        return Ok(database);
    }
    // Serialize creation and migration, not ordinary profile reads.
    let _migration = MIGRATION_GATE.lock().await;
    let mut database = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await
    .map_err(|error| {
        eprintln!("meowwave: profile database connection failed: {error}");
        AuthError::SyncStorageUnavailable
    })?;
    migration_compat::reconcile_lyrics_version(&mut database)
        .await
        .map_err(|error| {
            eprintln!("meowwave: profile migration reconciliation failed: {error}");
            AuthError::SyncStorageUnavailable
        })?;
    // Use the concrete connection to keep the Tauri command future Send.
    MIGRATIONS
        .run_direct(None, &mut database, false)
        .await
        .map_err(|error| {
            eprintln!("meowwave: profile database migration failed: {error}");
            AuthError::SyncStorageUnavailable
        })?;
    Ok(database)
}

async fn open_current(path: &Path) -> Option<SqliteConnection> {
    if !path.is_file() {
        return None;
    }
    let mut database = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await
    .ok()?;
    if !migrations_current(&mut database).await {
        return None;
    }
    Some(database)
}

async fn migrations_current(database: &mut SqliteConnection) -> bool {
    let Ok(applied) = sqlx::query_as::<_, (i64, Vec<u8>, bool)>(
        "SELECT version, checksum, success FROM _sqlx_migrations ORDER BY version",
    )
    .fetch_all(database)
    .await
    else {
        return false;
    };
    applied.len() == MIGRATIONS.iter().count()
        && applied
            .iter()
            .zip(MIGRATIONS.iter())
            .all(|(row, migration)| {
                row.2
                    && row.0 == migration.version
                    && row.1.as_slice() == migration.checksum.as_ref()
            })
}

pub(super) async fn open_offline_database(
    state: &AuthClient,
    session: &Session,
) -> Result<SqliteConnection, AuthError> {
    if !session.can_read_offline() {
        return Err(if session.offline.is_some() {
            AuthError::AuthSessionExpired
        } else {
            AuthError::ServerUnreachable
        });
    }
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Err(AuthError::ServerUnreachable);
    }
    open_database(&path).await
}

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
    update(&state, operation_id).await
}

async fn update(state: &AuthClient, operation_id: Uuid) -> Result<(), AuthError> {
    let _run = state
        .snapshot
        .try_lock()
        .map_err(|_| AuthError::SyncConflict)?;
    let (origin, account) = {
        let current = state.session.lock().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        require_profile(session, &session.origin, session.user.id)?;
        (session.origin.clone(), session.user.id)
    };
    let path = profile_path(&state.data_root, &origin, account);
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
        let mut current = state.session.lock().await;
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
            let mut current = state.session.lock().await;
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
    let current = state.session.lock().await;
    require_profile(
        current.as_ref().ok_or(AuthError::AuthSessionExpired)?,
        origin,
        account,
    )?;
    cache.publish(&snapshot.snapshot_cursor).await?;
    Ok(snapshot.snapshot_cursor)
}

pub(super) fn require_profile(
    session: &Session,
    origin: &Url,
    account: Uuid,
) -> Result<(), AuthError> {
    if session.user.id != account || &session.origin != origin {
        return Err(AuthError::AuthSessionExpired);
    }
    if !matches!(session.user.status, Status::Active) {
        return Err(AuthError::AuthForbidden);
    }
    Ok(())
}

fn valid_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= 4096
        && cursor
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(super) fn validate_like(
    payload: &Map<String, Value>,
    entity_id: Uuid,
    version: i64,
) -> Result<(), AuthError> {
    let payload_id = payload
        .get("entity_id")
        .and_then(Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok());
    if payload_id != Some(entity_id)
        || payload.get("version").and_then(Value::as_i64) != Some(version)
        || payload.get("active").and_then(Value::as_bool).is_none()
        || !payload
            .get("changed_at")
            .and_then(Value::as_str)
            .is_some_and(|date| !date.is_empty())
    {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(())
}

pub(super) fn upsert_key(
    kind: &str,
    entity_id: Uuid,
    version: i64,
    payload: &Map<String, Value>,
) -> Result<String, AuthError> {
    match kind {
        "like" | "save_album" | "follow_artist" => validate_like(payload, entity_id, version)?,
        "release" => release_projection::validate(payload, entity_id)?,
        "availability" => {
            let id = |field: &str| {
                payload
                    .get(field)
                    .and_then(Value::as_str)
                    .and_then(|id| Uuid::parse_str(id).ok())
            };
            let device = id("device_id").ok_or(AuthError::UnexpectedResponse)?;
            if payload.len() != 4
                || id("recording_id") != Some(entity_id)
                || !matches!(
                    payload.get("state").and_then(Value::as_str),
                    Some("available" | "missing" | "removed")
                )
                || !payload
                    .get("updated_at")
                    .and_then(Value::as_str)
                    .is_some_and(|date| !date.is_empty())
            {
                return Err(AuthError::UnexpectedResponse);
            }
            return Ok(format!("{device}/{entity_id}"));
        }
        _ => {}
    }
    Ok(entity_id.to_string())
}

pub(super) fn profile_path(root: &Path, origin: &Url, account: Uuid) -> PathBuf {
    let key = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("{origin}\0{account}").as_bytes(),
    );
    root.join("profiles")
        .join(key.to_string())
        .join("sync.sqlite")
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
