//! Local byte staging and inventory. A verified digest is not media identity
//! or permission to distribute. No staged object is advertised to Server.
use std::{
    error::Error,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use sha2::{Digest, Sha256};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    SqlitePool,
};
use uuid::Uuid;

mod connection;
mod deletion;
mod delivery;
pub mod dependencies;
mod inventory;
mod layout;
pub use layout::RepairSummary;
mod lyrics;
mod online_cache;
mod session;
mod worker;

use worker::failure::Failure;

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

#[derive(Clone, Copy)]
pub enum Kind {
    Audio,
    Artwork,
}

impl Kind {
    fn directory(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::Artwork => "artwork",
        }
    }
}

pub struct Storage {
    database: SqlitePool,
    root: PathBuf,
    budget: u64,
    reserve: u64,
    source_policy: meowwave_native_music::provider_registry::policy::StorageSourcePolicy,
    node_id: String,
    _lock: File,
    read_slots: std::sync::Arc<tokio::sync::Semaphore>,
    write_slot: Arc<tokio::sync::Semaphore>,
    lyrics_slot: tokio::sync::Semaphore,
}

fn safe_metadata(path: &Path) -> io::Result<Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("reparse point is not allowed"));
        }
    }
    if metadata.file_type().is_symlink() {
        return Err(io::Error::other("symlink is not allowed"));
    }
    Ok(metadata)
}

fn check_optional(path: &Path) -> io::Result<()> {
    match safe_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(io::Error::other("not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if safe_metadata(path)?.is_dir() {
                Ok(())
            } else {
                Err(io::Error::other("not a directory"))
            }
        }
        Err(error) => Err(error),
    }
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn hash_file(file: &mut File) -> io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut size = 0;
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    Ok((digest_hex(hasher), size))
}

fn digest_hex(hasher: Sha256) -> String {
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in hasher.finalize() {
        write!(&mut digest, "{byte:02x}").expect("writing to String cannot fail");
    }
    digest
}

// Read large local objects cooperatively so policy cancellation can stop a
// verification/copy before publication; no detached task owns managed names.
async fn hash_file_async(file: &mut tokio::fs::File) -> io::Result<(String, u64)> {
    use tokio::io::AsyncReadExt as _;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut size = 0;
    loop {
        let count = file.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
    Ok((digest_hex(hasher), size))
}

impl Storage {
    pub async fn open(root: &Path, budget: u64, reserve: u64) -> Result<Self> {
        let storage = Self::open_runtime(root, budget, reserve).await?;
        storage.reconcile().await?;
        Ok(storage)
    }

    /// Open the node without hashing the entire library first. The runtime
    /// publishes heartbeat immediately and gates writes until reconciliation.
    pub async fn open_runtime(root: &Path, budget: u64, reserve: u64) -> Result<Self> {
        if budget == 0 || budget > i64::MAX as u64 {
            return Err("invalid storage budget".into());
        }
        let source_policy = match std::env::var("MEOWWAVE_STORAGE_AUDIO_SOURCES") {
            Ok(value) if value.len() <= 4096 => {
                serde_json::from_str(&value).map_err(|_| "invalid Storage audio source policy")?
            }
            Err(std::env::VarError::NotPresent) => Default::default(),
            _ => return Err("invalid Storage audio source policy".into()),
        };
        let root = std::path::absolute(root)?;
        if root.components().any(|part| part == Component::ParentDir) {
            return Err("parent path components are not allowed".into());
        }
        for ancestor in root.ancestors() {
            if !safe_metadata(ancestor)?.is_dir() {
                return Err("storage root must be an existing directory".into());
            }
        }
        let lock_path = root.join("storage.lock");
        check_optional(&lock_path)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        fs2::FileExt::try_lock_exclusive(&lock)?;
        let temporary = root.join("temporary");
        // Working files orphaned by an interrupted run are not inventory and
        // nothing else writes here while the exclusive lock is free.
        let _ = fs::remove_dir_all(&temporary);
        ensure_directory(&temporary)?;
        for name in ["storage.sqlite", "storage.sqlite-wal", "storage.sqlite-shm"] {
            check_optional(&root.join(name))?;
        }
        let database = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(root.join("storage.sqlite"))
                    .create_if_missing(true)
                    .journal_mode(SqliteJournalMode::Wal)
                    .foreign_keys(true)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await?;
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS identity (
                singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                node_id TEXT NOT NULL
             ) STRICT;
             CREATE TABLE IF NOT EXISTS staged_objects (
                kind TEXT NOT NULL CHECK (kind IN ('audio', 'artwork')),
                digest TEXT NOT NULL CHECK (length(digest) = 64 AND digest NOT GLOB '*[^0-9a-f]*'),
                size_bytes INTEGER NOT NULL CHECK (size_bytes > 0),
                state TEXT NOT NULL CHECK (state IN ('pending', 'verified_bytes', 'missing', 'corrupt')),
                PRIMARY KEY (kind, digest)
             ) STRICT;
             CREATE TABLE IF NOT EXISTS object_paths (
                kind TEXT NOT NULL, digest TEXT NOT NULL,
                relative_path TEXT NOT NULL COLLATE NOCASE UNIQUE,
                PRIMARY KEY (kind, digest)
             ) STRICT;",
        )
        .execute(&database)
        .await?;
        sqlx::raw_sql(online_cache::SCHEMA)
            .execute(&database)
            .await?;
        sqlx::query("INSERT INTO identity VALUES (1, ?) ON CONFLICT(singleton) DO NOTHING")
            .bind(Uuid::new_v4().to_string())
            .execute(&database)
            .await?;
        let node_id = sqlx::query_scalar("SELECT node_id FROM identity")
            .fetch_one(&database)
            .await?;
        let storage = Self {
            database,
            root,
            budget,
            reserve,
            source_policy,
            node_id,
            _lock: lock,
            read_slots: std::sync::Arc::new(tokio::sync::Semaphore::new(4)),
            write_slot: Arc::new(tokio::sync::Semaphore::new(1)),
            lyrics_slot: tokio::sync::Semaphore::new(1),
        };
        Ok(storage)
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    async fn object_path(&self, kind: &str, digest: &str) -> Result<PathBuf> {
        if !valid_digest(digest) || !matches!(kind, "audio" | "artwork") {
            return Err("invalid object identity".into());
        }
        let named: Option<String> = sqlx::query_scalar(
            "SELECT relative_path FROM object_paths WHERE kind = ? AND digest = ?",
        )
        .bind(kind)
        .bind(digest)
        .fetch_optional(&self.database)
        .await?;
        if let Some(relative) = named {
            return layout::resolve(&self.root, &relative);
        }
        let directory = self.root.join(kind);
        ensure_directory(&directory)?;
        let prefix = directory.join(&digest[..2]);
        ensure_directory(&prefix)?;
        Ok(prefix.join(format!("{digest}.blob")))
    }

    async fn inspect_object(path: &Path, digest: &str, size: u64) -> Result<&'static str> {
        match safe_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("missing"),
            Err(error) => Err(error.into()),
            Ok(metadata) if !metadata.is_file() || metadata.len() != size => Ok("corrupt"),
            Ok(_) => {
                let (actual, length) =
                    hash_file_async(&mut tokio::fs::File::open(path).await?).await?;
                Ok(if actual == digest && length == size {
                    "verified_bytes"
                } else {
                    "corrupt"
                })
            }
        }
    }

    pub async fn reconcile(&self) -> Result<()> {
        self.reconcile_from(&mut None).await
    }

    async fn reconcile_from(&self, after: &mut Option<(String, String)>) -> Result<()> {
        loop {
            let (kind, digest) = after
                .as_ref()
                .map_or(("", ""), |(k, d)| (k.as_str(), d.as_str()));
            let rows: Vec<(String, String, i64)> = sqlx::query_as(
                "SELECT kind, digest, size_bytes FROM staged_objects
                 WHERE (kind, digest) > (?, ?) ORDER BY kind, digest LIMIT 128",
            )
            .bind(kind)
            .bind(digest)
            .fetch_all(&self.database)
            .await?;
            if rows.is_empty() {
                return Ok(());
            }
            for (kind, digest, size) in rows {
                let path = self.object_path(&kind, &digest).await?;
                let state = Self::inspect_object(&path, &digest, u64::try_from(size)?).await?;
                sqlx::query("UPDATE staged_objects SET state = ? WHERE kind = ? AND digest = ?")
                    .bind(state)
                    .bind(&kind)
                    .bind(&digest)
                    .execute(&self.database)
                    .await?;
                if kind == "audio" && state != "verified_bytes" {
                    sqlx::query("UPDATE online_cache_entries SET linked=0 WHERE digest=?")
                        .bind(&digest)
                        .execute(&self.database)
                        .await?;
                }
                *after = Some((kind, digest));
            }
        }
    }

    /// Stage an explicitly provided local file with a known digest. This does
    /// not validate codec, provenance or rights and never marks an asset ready.
    pub async fn stage(&mut self, kind: Kind, source: &Path, digest: &str) -> Result<()> {
        self.stage_with_budget(kind, source, digest, self.budget)
            .await
    }

    async fn stage_with_budget(
        &self,
        kind: Kind,
        source: &Path,
        digest: &str,
        budget: u64,
    ) -> Result<()> {
        let kind = kind.directory();
        let path = self.object_path(kind, digest).await?;
        let metadata = safe_metadata(source)?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(Failure::InvalidMedia.into());
        }
        let size = metadata.len();
        let bytes = i64::try_from(size)?;
        let state = Self::inspect_object(&path, digest, size).await?;
        if state == "corrupt" {
            return Err("existing object is corrupt; refusing overwrite".into());
        }
        if state == "missing" {
            let used: i64 = sqlx::query_scalar(
                "SELECT coalesce(sum(size_bytes), 0) FROM staged_objects
                 WHERE state <> 'missing' AND NOT (kind = ? AND digest = ?)",
            )
            .bind(kind)
            .bind(digest)
            .fetch_one(&self.database)
            .await?;
            if u64::try_from(used)?
                .saturating_add(self.cache_bytes().await?)
                .saturating_add(size)
                > self.budget.min(budget)
                || fs2::available_space(&self.root)? < size.saturating_add(self.reserve)
            {
                return Err(Failure::DiskFull.into());
            }
            let temporary = self.root.join("temporary");
            ensure_directory(&temporary)?;
            use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
            let file = tempfile::NamedTempFile::new_in(temporary)?;
            let mut writer = tokio::fs::File::from_std(file.reopen()?);
            let mut source = tokio::fs::File::open(source).await?.take(size + 1);
            let copied = tokio::io::copy(&mut source, &mut writer).await?;
            writer.flush().await?;
            if copied != size
                || hash_file_async(&mut tokio::fs::File::from_std(file.reopen()?)).await?
                    != (digest.to_owned(), size)
            {
                return Err(Failure::InvalidMedia.into());
            }
            writer.sync_all().await?;
            drop(writer);
            self.record(kind, digest, bytes, "pending").await?;
            file.persist_noclobber(&path)?;
            #[cfg(unix)]
            File::open(path.parent().ok_or("invalid object path")?)?.sync_all()?;
        }
        self.record(kind, digest, bytes, "verified_bytes").await
    }

    // Only the worker, after independently checking the replacement bytes,
    // may quarantine a corrupt managed regular file. Never overwrite it.
    async fn quarantine_corrupt(&self, kind: Kind, digest: &str, size: u64) -> Result<()> {
        let path = self.object_path(kind.directory(), digest).await?;
        if Self::inspect_object(&path, digest, size).await? != "corrupt" {
            return Ok(());
        }
        if !safe_metadata(&path)?.is_file() {
            return Err("corrupt object is not a regular file".into());
        }
        let quarantine = self.root.join("quarantine");
        ensure_directory(&quarantine)?;
        let destination = quarantine.join(format!("{}-{digest}.blob", Uuid::new_v4()));
        fs::rename(&path, destination)?;
        #[cfg(unix)]
        {
            File::open(&quarantine)?.sync_all()?;
            File::open(path.parent().ok_or("invalid object path")?)?.sync_all()?;
        }
        self.record(kind.directory(), digest, i64::try_from(size)?, "missing")
            .await
    }

    async fn record(&self, kind: &str, digest: &str, size: i64, state: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO staged_objects VALUES (?, ?, ?, ?)
             ON CONFLICT(kind, digest) DO UPDATE SET state = excluded.state,
             size_bytes = excluded.size_bytes",
        )
        .bind(kind)
        .bind(digest)
        .bind(size)
        .bind(state)
        .execute(&self.database)
        .await?;
        if kind == "audio" && state != "verified_bytes" {
            sqlx::query("UPDATE online_cache_entries SET linked=0 WHERE digest=?")
                .bind(digest)
                .execute(&self.database)
                .await?;
        }
        Ok(())
    }

    pub async fn close(self) {
        self.database.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn opening_clears_orphaned_temporary_files() {
        let root = tempfile::tempdir().unwrap();
        let temporary = root.path().join("temporary");
        fs::create_dir_all(temporary.join("orphan-dir")).unwrap();
        fs::write(temporary.join("orphan.tmp"), b"stale").unwrap();
        fs::write(temporary.join("orphan-dir").join("nested.tmp"), b"stale").unwrap();
        let storage = Storage::open(root.path(), 100, 0).await.unwrap();
        assert_eq!(fs::read_dir(&temporary).unwrap().count(), 0);
        storage.close().await;
    }
}
