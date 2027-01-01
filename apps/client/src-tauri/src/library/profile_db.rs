use reqwest::Url;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

use crate::auth::{AuthClient, AuthError, Session};

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(windows)]
pub(crate) mod location;
mod migration_compat;

static MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!();
// run_direct does not serialize concurrent SQLite migration readers/writers.
// Background workers share this gate; never hold it for ordinary database work.
static MIGRATION_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) async fn open_database(path: &Path) -> Result<SqliteConnection, AuthError> {
    let parent = path.parent().ok_or(AuthError::SyncStorageUnavailable)?;
    #[cfg(windows)]
    let existing = location::requires_existing(path)?;
    #[cfg(not(windows))]
    let existing = false;
    if !existing {
        std::fs::create_dir_all(parent).map_err(|error| {
            eprintln!("meowwave: profile directory creation failed: {error}");
            AuthError::SyncStorageUnavailable
        })?;
    }
    // Existing profiles need only a read of the complete migration ledger.
    if let Some(database) = open_current(path).await {
        return Ok(database);
    }
    // Serialize creation and migration, not ordinary profile reads.
    let _migration = MIGRATION_GATE.lock().await;
    #[cfg(windows)]
    if existing {
        location::requires_existing(path)?;
    }
    let mut database = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(!existing)
            .busy_timeout(Duration::from_secs(5)),
    )
    .await
    .map_err(|error| {
        eprintln!("meowwave: profile database connection failed: {error}");
        AuthError::SyncStorageUnavailable
    })?;
    migration_compat::reconcile(&mut database)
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

pub(crate) async fn open_offline_database(
    state: &AuthClient,
    session: &Session,
) -> Result<SqliteConnection, AuthError> {
    if !session.can_read_offline() {
        return Err(if session.has_offline_grant() {
            AuthError::AuthSessionExpired
        } else {
            AuthError::ServerUnreachable
        });
    }
    let path = profile_path(&state.data_root, &session.origin, session.user.id)?;
    if !path
        .try_exists()
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        return Err(AuthError::ServerUnreachable);
    }
    open_database(&path).await
}

pub(crate) fn profile_key(origin: &Url, account: Uuid) -> Uuid {
    Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        format!("{origin}\0{account}").as_bytes(),
    )
}

pub(crate) fn profile_path(root: &Path, origin: &Url, account: Uuid) -> Result<PathBuf, AuthError> {
    let key = profile_key(origin, account);
    #[cfg(windows)]
    {
        location::resolve(root, key)
    }
    #[cfg(not(windows))]
    {
        Ok(root
            .join("profiles")
            .join(key.to_string())
            .join("sync.sqlite"))
    }
}

#[cfg(test)]
pub(in crate::library) fn migrations() -> &'static sqlx::migrate::Migrator {
    &MIGRATIONS
}
