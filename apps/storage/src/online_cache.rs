//! Separate online-only files. No cache entry is published by the permanent
//! inventory; a verified cache file must be promoted explicitly.
use super::{
    connection::{self, Credentials},
    ensure_directory, hash_file_async, safe_metadata, valid_digest, Failure, Result, Storage,
};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub(crate) struct CachePolicy {
    pub(crate) limit_bytes: u64,
    pub(crate) ttl_ms: i64,
}

fn now_ms() -> Result<i64> {
    Ok(i64::try_from(
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
    )?)
}

pub(super) const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS online_cache_entries (
       digest TEXT PRIMARY KEY NOT NULL CHECK(length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*'),
       size_bytes INTEGER NOT NULL CHECK(size_bytes>0),
       last_accessed_at INTEGER NOT NULL,
       expires_at INTEGER NOT NULL,
       state TEXT NOT NULL CHECK(state IN ('pending','verified_bytes')),
       linked INTEGER NOT NULL DEFAULT 0 CHECK(linked IN (0,1))
     ) STRICT;";

#[derive(Deserialize)]
struct Evicted {
    evicted: bool,
}

impl Storage {
    pub(super) fn cache_path(&self, digest: &str) -> Result<PathBuf> {
        if !valid_digest(digest) {
            return Err("invalid cache digest".into());
        }
        let dir = self.root.join("online-cache");
        ensure_directory(&dir)?;
        let prefix = dir.join(&digest[..2]);
        ensure_directory(&prefix)?;
        Ok(prefix.join(format!("{digest}.blob")))
    }

    pub(super) async fn cache_bytes(&self) -> Result<u64> {
        let used: i64 =
            sqlx::query_scalar("SELECT coalesce(sum(c.size_bytes),0) FROM online_cache_entries c WHERE c.linked=0 OR NOT EXISTS (SELECT 1 FROM staged_objects s WHERE s.kind='audio' AND s.digest=c.digest AND s.state<>'missing')")
                .fetch_one(&self.database)
                .await?;
        Ok(u64::try_from(used)?)
    }

    async fn cache_logical_bytes(&self) -> Result<u64> {
        let used: i64 =
            sqlx::query_scalar("SELECT coalesce(sum(size_bytes),0) FROM online_cache_entries")
                .fetch_one(&self.database)
                .await?;
        Ok(u64::try_from(used)?)
    }

    pub(super) async fn total_used(&self) -> Result<u64> {
        let used: i64 = sqlx::query_scalar(
            "SELECT coalesce(sum(size_bytes),0) FROM staged_objects WHERE state<>'missing'",
        )
        .fetch_one(&self.database)
        .await?;
        Ok(u64::try_from(used)?.saturating_add(self.cache_bytes().await?))
    }

    // Eviction is serialized with persistent writes by the caller's write
    // slot and with all in-flight HTTP bodies by the four read slots.
    // The server protects active playback and just-issued grants too.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn trim_cache(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &CachePolicy,
        disk_budget: u64,
        incoming_cache: u64,
        incoming_disk: u64,
        exclude: Option<&str>,
    ) -> Result<()> {
        let now = now_ms()?;
        let rows: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT digest,size_bytes,min(expires_at,last_accessed_at+?2) AS expires_at FROM online_cache_entries
             WHERE (?1 IS NULL OR digest<>?1) ORDER BY last_accessed_at,digest",
        )
        .bind(exclude)
        .bind(policy.ttl_ms)
        .fetch_all(&self.database)
        .await?;
        let mut cached = self.cache_logical_bytes().await?;
        let mut used = self.total_used().await?;
        let budget = self.budget.min(disk_budget);
        for (digest, size, expiry) in rows {
            if expiry > now
                && cached.saturating_add(incoming_cache) <= policy.limit_bytes
                && used.saturating_add(incoming_disk) <= budget
            {
                continue;
            }
            // Release the global read permits between candidates so unrelated
            // playback is not blocked across an entire eviction sweep.
            let Ok(_readers) = self.read_slots.clone().try_acquire_many_owned(4) else {
                break;
            };
            let url =
                connection::server_origin(&credentials.server)?.join("/v1/storage/cache/evict")?;
            let response = client
                .post(url)
                .bearer_auth(&credentials.credential)
                .json(&json!({"generation":credentials.generation,"digest":digest}))
                .send()
                .await?;
            if !response.status().is_success() {
                continue;
            }
            if !connection::decode::<Evicted>(response).await?.evicted {
                continue;
            }
            let path = self.cache_path(&digest)?;
            match safe_metadata(&path) {
                Ok(meta) if meta.is_file() => fs::remove_file(&path)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return Err("unsafe cache entry".into()),
            }
            sqlx::query("DELETE FROM online_cache_entries WHERE digest=?")
                .bind(&digest)
                .execute(&self.database)
                .await?;
            let size = u64::try_from(size)?;
            cached = cached.saturating_sub(size);
            used = self.total_used().await?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn persist_cache(
        &self,
        client: &Client,
        credentials: &Credentials,
        policy: &CachePolicy,
        disk_budget: u64,
        source: &Path,
        digest: &str,
        size: u64,
    ) -> Result<()> {
        if size == 0 || size > policy.limit_bytes || size > self.budget.min(disk_budget) {
            return Err(Failure::DiskFull.into());
        }
        let path = self.cache_path(digest)?;
        let bytes = i64::try_from(size)?;
        let now = now_ms()?;
        if Self::inspect_object(&path, digest, size).await? == "verified_bytes" {
            return self
                .record_cache(digest, bytes, now, policy.ttl_ms, "verified_bytes")
                .await;
        }
        if safe_metadata(&path).is_ok() {
            return Err(Failure::InvalidMedia.into());
        }
        self.trim_cache(
            client,
            credentials,
            policy,
            disk_budget,
            size,
            size,
            Some(digest),
        )
        .await?;
        // A missing entry from an interrupted placement is not counted twice.
        let prior: Option<i64> =
            sqlx::query_scalar("SELECT size_bytes FROM online_cache_entries WHERE digest=?")
                .bind(digest)
                .fetch_optional(&self.database)
                .await?;
        let prior = u64::try_from(prior.unwrap_or_default())?;
        if self
            .cache_logical_bytes()
            .await?
            .saturating_sub(prior)
            .saturating_add(size)
            > policy.limit_bytes
            || self
                .total_used()
                .await?
                .saturating_sub(prior)
                .saturating_add(size)
                > self.budget.min(disk_budget)
            || fs2::available_space(&self.root)? < size.saturating_add(self.reserve)
        {
            return Err(Failure::DiskFull.into());
        }
        let temp = tempfile::NamedTempFile::new_in(self.root.join("temporary"))?;
        let mut writer = tokio::fs::File::from_std(temp.reopen()?);
        let mut reader = tokio::fs::File::open(source)
            .await?
            .take(size.saturating_add(1));
        let copied = tokio::io::copy(&mut reader, &mut writer).await?;
        writer.flush().await?;
        if copied != size
            || hash_file_async(&mut tokio::fs::File::from_std(temp.reopen()?)).await?
                != (digest.to_owned(), size)
        {
            return Err(Failure::InvalidMedia.into());
        }
        writer.sync_all().await?;
        drop(writer);
        self.record_cache(digest, bytes, now, policy.ttl_ms, "pending")
            .await?;
        temp.persist_noclobber(&path)?;
        #[cfg(unix)]
        fs::File::open(path.parent().ok_or("invalid cache parent")?)?.sync_all()?;
        self.record_cache(digest, bytes, now, policy.ttl_ms, "verified_bytes")
            .await
    }

    async fn record_cache(
        &self,
        digest: &str,
        bytes: i64,
        now: i64,
        ttl: i64,
        state: &str,
    ) -> Result<()> {
        sqlx::query("INSERT INTO online_cache_entries(digest,size_bytes,last_accessed_at,expires_at,state) VALUES(?,?,?,?,?)
            ON CONFLICT(digest) DO UPDATE SET size_bytes=excluded.size_bytes,
             last_accessed_at=excluded.last_accessed_at,expires_at=excluded.expires_at,state=excluded.state,
             linked=CASE WHEN excluded.state='pending' THEN 0 ELSE linked END")
            .bind(digest).bind(bytes).bind(now).bind(now.saturating_add(ttl)).bind(state)
            .execute(&self.database).await?;
        Ok(())
    }

    pub(super) async fn cache_read_path(&self, digest: &str, size: u64) -> Result<PathBuf> {
        let stored: Option<i64> = sqlx::query_scalar(
            "SELECT size_bytes FROM online_cache_entries WHERE digest=? AND state='verified_bytes'",
        )
        .bind(digest)
        .fetch_optional(&self.database)
        .await?;
        if stored != i64::try_from(size).ok() {
            return Err("cache object missing".into());
        }
        sqlx::query("UPDATE online_cache_entries SET expires_at=?1+max(0,expires_at-last_accessed_at),last_accessed_at=?1 WHERE digest=?2")
            .bind(now_ms()?)
            .bind(digest)
            .execute(&self.database)
            .await?;
        self.cache_path(digest)
    }
}

#[derive(Deserialize)]
pub(crate) struct Promotion {
    pub(crate) digest: String,
    pub(crate) size_bytes: u64,
    pub(crate) source_id: String,
    pub(crate) duration_ms: i64,
}

impl Storage {
    pub(super) async fn invalidate_cache(
        &self,
        client: &Client,
        credentials: &Credentials,
        digest: &str,
    ) -> Result<()> {
        let url =
            connection::server_origin(&credentials.server)?.join("/v1/storage/cache/evict")?;
        let response = client
            .post(url)
            .bearer_auth(&credentials.credential)
            .json(&json!({"generation":credentials.generation,"digest":digest,"missing":true}))
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(Failure::Network.into());
        }
        sqlx::query("UPDATE online_cache_entries SET expires_at=0,state='pending' WHERE digest=?")
            .bind(digest)
            .execute(&self.database)
            .await?;
        Ok(())
    }

    pub(super) async fn promote_cache_file(
        &self,
        cache: &Path,
        digest: &str,
        size: u64,
        budget: u64,
    ) -> Result<()> {
        let path = self.object_path("audio", digest).await?;
        let bytes = i64::try_from(size)?;
        if Self::inspect_object(&path, digest, size).await? == "verified_bytes" {
            return self.record("audio", digest, bytes, "verified_bytes").await;
        }
        if self.total_used().await? > self.budget.min(budget) {
            return Err(Failure::DiskFull.into());
        }
        if fs::hard_link(cache, &path).is_ok() {
            // The cache file is already fully verified and synced. A second
            // name does not consume another object worth of disk space.
            self.record("audio", digest, bytes, "verified_bytes")
                .await?;
            sqlx::query("UPDATE online_cache_entries SET linked=1 WHERE digest=?")
                .bind(digest)
                .execute(&self.database)
                .await?;
            #[cfg(unix)]
            fs::File::open(path.parent().ok_or("invalid promotion parent")?)?.sync_all()?;
            Ok(())
        } else {
            self.stage_with_budget(super::Kind::Audio, cache, digest, budget)
                .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Json, Router};
    use std::sync::Arc;

    #[tokio::test]
    async fn cache_limit_lru_ttl_and_promotion_do_not_enter_permanent_inventory() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/v1/storage/cache/evict",
            post(|| async { Json(json!({"evicted":true})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let root = tempfile::tempdir().unwrap();
        let storage = Storage::open(root.path(), 100, 0).await.unwrap();
        let credentials = Credentials {
            node_id: storage.node_id.clone(),
            server: format!("http://{addr}/"),
            credential: "test".into(),
            generation: 1,
            read_public_key: String::new(),
        };
        let client = connection::client().unwrap();
        let policy = CachePolicy {
            limit_bytes: 6,
            ttl_ms: 60000,
        };
        let hashes = [
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "cb8379ac2098aa165029e3938a51da0bcecfc008fd6795f401178647f96c5b34",
            "50ae61e841fac4e8f9e40baf2ad36ec868922ea48368c18f9535e47db56dd7fb",
        ];
        for (index, data) in [b"abc", b"def", b"ghi"].into_iter().enumerate() {
            let source = root.path().join(format!("synthetic-{index}"));
            fs::write(&source, data).unwrap();
            storage
                .persist_cache(
                    &client,
                    &credentials,
                    &policy,
                    100,
                    &source,
                    hashes[index],
                    3,
                )
                .await
                .unwrap();
            sqlx::query("UPDATE online_cache_entries SET last_accessed_at=? WHERE digest=?")
                .bind(now_ms().unwrap() - 1000 + index as i64)
                .bind(hashes[index])
                .execute(&storage.database)
                .await
                .unwrap();
        }
        assert_eq!(storage.cache_bytes().await.unwrap(), 6);
        assert!(!storage.cache_path(hashes[0]).unwrap().exists());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM staged_objects")
                .fetch_one(&storage.database)
                .await
                .unwrap(),
            0
        );
        let reader = Arc::clone(&storage.read_slots)
            .acquire_owned()
            .await
            .unwrap();
        let small = CachePolicy {
            limit_bytes: 3,
            ttl_ms: 60000,
        };
        storage
            .trim_cache(&client, &credentials, &small, 100, 0, 0, None)
            .await
            .unwrap();
        assert_eq!(storage.cache_bytes().await.unwrap(), 6);
        drop(reader);
        storage
            .trim_cache(&client, &credentials, &small, 100, 0, 0, None)
            .await
            .unwrap();
        assert_eq!(storage.cache_bytes().await.unwrap(), 3);
        assert!(!storage.cache_path(hashes[1]).unwrap().exists());
        let cache = storage.cache_read_path(hashes[2], 3).await.unwrap();
        storage
            .promote_cache_file(&cache, hashes[2], 3, 100)
            .await
            .unwrap();
        let permanent = storage.object_path("audio", hashes[2]).await.unwrap();
        assert_eq!(fs::read(&permanent).unwrap(), b"ghi");
        let linked: i64 =
            sqlx::query_scalar("SELECT linked FROM online_cache_entries WHERE digest=?")
                .bind(hashes[2])
                .fetch_one(&storage.database)
                .await
                .unwrap();
        assert_eq!(
            storage.total_used().await.unwrap(),
            if linked == 1 { 3 } else { 6 }
        );
        sqlx::query("UPDATE online_cache_entries SET expires_at=0")
            .execute(&storage.database)
            .await
            .unwrap();
        storage
            .trim_cache(&client, &credentials, &policy, 100, 0, 0, None)
            .await
            .unwrap();
        assert!(!cache.exists());
        assert_eq!(fs::read(permanent).unwrap(), b"ghi");
        assert_eq!(storage.total_used().await.unwrap(), 3);
        server.abort();
    }
}
