//! Explicit offline repair of registered audio that lacked an album on upload.
//! A durable intent plus copy-before-switch keeps the registry readable even
//! after interruption. Unknown/unregistered files are never moved.
use super::*;
use std::{
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Default)]
pub struct RepairSummary {
    pub moved: usize,
    pub skipped: usize,
    pub errors: usize,
}

struct Move {
    digest: String,
    size_bytes: i64,
    old_path: String,
    new_path: String,
}

fn has_sidecars(path: &Path) -> Result<bool> {
    let parent = path.parent().ok_or("invalid audio path")?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("invalid audio name")?;
    let prefix = format!("{stem}.").to_lowercase();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if entry.path() != path
            && entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .starts_with(&prefix)
        {
            // Includes owned lyric manifests, LRC/TXT and any unknown
            // similarly named companion. Do not separate them from audio.
            return Ok(true);
        }
    }
    Ok(false)
}

impl Storage {
    /// Run only as a separate offline command while holding the Storage root lock.
    /// A file with a companion sidecar or unsafe/corrupt data is left untouched.
    pub async fn repair_unknown_albums(&mut self) -> Result<RepairSummary> {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS layout_repair_journal (
                digest TEXT PRIMARY KEY, size_bytes INTEGER NOT NULL,
                old_path TEXT NOT NULL, new_path TEXT NOT NULL COLLATE NOCASE UNIQUE
             ) STRICT",
        )
        .execute(&self.database)
        .await?;
        let pending: Vec<(String, i64, String, String)> = sqlx::query_as(
            "SELECT digest,size_bytes,old_path,new_path FROM layout_repair_journal ORDER BY digest",
        )
        .fetch_all(&self.database)
        .await?;
        let mut summary = RepairSummary::default();
        for (digest, size_bytes, old_path, new_path) in pending {
            let row = Move {
                digest,
                size_bytes,
                old_path,
                new_path,
            };
            if self.finish_album_repair(&row).await.is_ok() {
                summary.moved += 1;
            } else {
                summary.errors += 1;
            }
        }
        let candidates: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT p.digest,p.relative_path,s.size_bytes FROM object_paths p
             JOIN staged_objects s ON (s.kind,s.digest)=(p.kind,p.digest)
             WHERE p.kind='audio' AND s.state='verified_bytes'
               AND NOT EXISTS (SELECT 1 FROM layout_repair_journal j WHERE j.digest=p.digest)
             ORDER BY p.digest",
        )
        .fetch_all(&self.database)
        .await?;
        for (digest, path, size) in candidates {
            let parts: Vec<_> = path.split('/').collect();
            if parts.len() != 3 || !unknown_album(parts[1]) {
                continue;
            }
            match self
                .plan_album_repair(&digest, &path, size, parts[0], parts[2])
                .await
            {
                Ok(Some(row)) => {
                    if self.finish_album_repair(&row).await.is_ok() {
                        summary.moved += 1;
                    } else {
                        summary.errors += 1;
                    }
                }
                Ok(None) => summary.skipped += 1,
                Err(_) => summary.errors += 1,
            }
        }
        Ok(summary)
    }

    async fn plan_album_repair(
        &self,
        digest: &str,
        old_path: &str,
        size: i64,
        artist: &str,
        filename: &str,
    ) -> Result<Option<Move>> {
        let old = resolve(&self.root, old_path)?;
        if Self::inspect_object(&old, digest, u64::try_from(size)?).await? != "verified_bytes"
            || has_sidecars(&old)?
        {
            return Ok(None);
        }
        let mut placement = Placement {
            artist: Some(artist.to_owned()),
            ..Placement::default()
        };
        placement.complete_from_file(&old).await;
        if missing_name(&placement.album, "Unknown album") {
            return Ok(None);
        }
        let base = placement.media_placement().album_path(filename);
        if base == old_path {
            return Ok(None);
        }
        let mut new_path = base.clone();
        if self.repair_destination_occupied(&new_path).await? {
            new_path = collision_path(&base, digest).ok_or("missing extension")?;
            if self.repair_destination_occupied(&new_path).await? {
                return Ok(None);
            }
        }
        sqlx::query("INSERT INTO layout_repair_journal VALUES(?,?,?,?)")
            .bind(digest)
            .bind(size)
            .bind(old_path)
            .bind(&new_path)
            .execute(&self.database)
            .await?;
        Ok(Some(Move {
            digest: digest.to_owned(),
            size_bytes: size,
            old_path: old_path.to_owned(),
            new_path,
        }))
    }

    async fn repair_destination_occupied(&self, relative: &str) -> Result<bool> {
        let reserved: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM object_paths WHERE relative_path=?)
               OR EXISTS(SELECT 1 FROM layout_repair_journal WHERE new_path=?)",
        )
        .bind(relative)
        .bind(relative)
        .fetch_one(&self.database)
        .await?;
        Ok(reserved || occupied(&resolve(&self.root, relative)?)?)
    }

    async fn finish_album_repair(&self, row: &Move) -> Result<()> {
        let registered: Option<i64> = sqlx::query_scalar(
            "SELECT size_bytes FROM staged_objects WHERE kind='audio' AND digest=?",
        )
        .bind(&row.digest)
        .fetch_optional(&self.database)
        .await?;
        if registered != Some(row.size_bytes) {
            return Err("audio object was removed or changed after the repair was planned".into());
        }
        let current: String = sqlx::query_scalar(
            "SELECT relative_path FROM object_paths WHERE kind='audio' AND digest=?",
        )
        .bind(&row.digest)
        .fetch_one(&self.database)
        .await?;
        if current != row.old_path && current != row.new_path {
            return Err("registered path changed".into());
        }
        let old = resolve(&self.root, &row.old_path)?;
        let new = resolve(&self.root, &row.new_path)?;
        let size = u64::try_from(row.size_bytes)?;
        let source = Self::inspect_object(&old, &row.digest, size).await?;
        let destination = Self::inspect_object(&new, &row.digest, size).await?;
        if current == row.old_path && source == "verified_bytes" && has_sidecars(&old)? {
            return Err("source has companion files".into());
        }
        if destination == "missing" {
            if source != "verified_bytes" || has_sidecars(&old)? {
                return Err("source cannot safely be moved".into());
            }
            if fs::hard_link(&old, &new).is_err() {
                // Filesystems without hard links can still use a verified,
                // non-clobbering copy, provided the temporary space is available.
                if fs2::available_space(&self.root)? < size.saturating_add(self.reserve) {
                    return Err("not enough temporary space for repair".into());
                }
                let mut temp =
                    tempfile::NamedTempFile::new_in(new.parent().ok_or("invalid path")?)?;
                io::copy(&mut fs::File::open(&old)?.take(size + 1), &mut temp)?;
                temp.as_file().sync_all()?;
                if Storage::inspect_object(temp.path(), &row.digest, size).await?
                    != "verified_bytes"
                {
                    return Err("repair copy verification failed".into());
                }
                temp.persist_noclobber(&new)?;
            }
            #[cfg(unix)]
            fs::File::open(new.parent().ok_or("invalid path")?)?.sync_all()?;
        }
        if Self::inspect_object(&new, &row.digest, size).await? != "verified_bytes" {
            return Err("destination does not contain original bytes".into());
        }
        let mut tx = self.database.begin().await?;
        sqlx::query("UPDATE object_paths SET relative_path=? WHERE kind='audio' AND digest=? AND relative_path IN (?,?)")
            .bind(&row.new_path).bind(&row.digest).bind(&row.old_path).bind(&row.new_path)
            .execute(&mut *tx).await?;
        sqlx::query(
            "UPDATE staged_objects SET state='verified_bytes' WHERE kind='audio' AND digest=?",
        )
        .bind(&row.digest)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        // After the registry commits, remove only the still-verified previous
        // managed file; never delete a changed or newly unrelated file.
        if Self::inspect_object(&old, &row.digest, size).await? == "verified_bytes"
            && !has_sidecars(&old)?
        {
            fs::remove_file(&old)?;
            #[cfg(unix)]
            fs::File::open(old.parent().ok_or("invalid path")?)?.sync_all()?;
        }
        sqlx::query("DELETE FROM layout_repair_journal WHERE digest=?")
            .bind(&row.digest)
            .execute(&self.database)
            .await?;
        Ok(())
    }
}

fn unknown_album(value: &str) -> bool {
    value.eq_ignore_ascii_case("Unknown album")
        || value.split_once(" - ").is_some_and(|(year, album)| {
            year.len() == 4
                && year.bytes().all(|b| b.is_ascii_digit())
                && album.eq_ignore_ascii_case("Unknown album")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    const FIXTURE: &str = "ZkxhQwAAACISABIAAAANAAANCsRA8AAAETrqd1mm6BHm3yxYfVK3laE2hAAAtQwAAABMYXZmNjEuNy4xMDMIAAAAEwAAAHRpdGxlPUZpeHR1cmUgVHJhY2sYAAAAYXJ0aXN0PTlMYW5hIGZlYXQuIEd1ZXN0EQAAAEFMQlVNQVJUSVNUPTlMYW5hDwAAAGFsYnVtPVRVUk4gT1ZFUgkAAABkYXRlPTIwMjQNAAAAVFJBQ0tOVU1CRVI9MgwAAABESVNDTlVNQkVSPTEUAAAAZW5jb2Rlcj1MYXZmNjEuNy4xMDP/+HkIABE5jAAAAMQN";

    async fn seed(storage: &mut Storage, root: &Path) -> (String, Vec<u8>) {
        let bytes = STANDARD.decode(FIXTURE).unwrap();
        let source = root.join("fixture.flac");
        fs::write(&source, &bytes).unwrap();
        let (digest, _) = crate::hash_file(&mut fs::File::open(&source).unwrap()).unwrap();
        storage
            .register_path(
                Kind::Audio,
                &digest,
                "9Lana/Unknown album/Fixture Track.flac",
            )
            .await
            .unwrap();
        storage.stage(Kind::Audio, &source, &digest).await.unwrap();
        (digest, bytes)
    }

    #[tokio::test]
    async fn repair_preserves_bytes_registry_unregistered_files_and_resumes_after_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut storage = Storage::open(root, 100_000, 0).await.unwrap();
        let (digest, bytes) = seed(&mut storage, root).await;
        let old = storage.object_path("audio", &digest).await.unwrap();
        let cover = old.with_file_name("cover.png");
        fs::write(&cover, b"unregistered").unwrap();
        // Simulate interruption after the copy has been made but before its
        // path has been committed. Normal reconciliation still sees old.
        sqlx::query("CREATE TABLE layout_repair_journal(digest TEXT PRIMARY KEY,size_bytes INTEGER NOT NULL,old_path TEXT NOT NULL,new_path TEXT NOT NULL COLLATE NOCASE UNIQUE) STRICT").execute(&storage.database).await.unwrap();
        let row = storage
            .plan_album_repair(
                &digest,
                "9Lana/Unknown album/Fixture Track.flac",
                bytes.len() as i64,
                "9Lana",
                "Fixture Track.flac",
            )
            .await
            .unwrap()
            .unwrap();
        let destination = resolve(root, &row.new_path).unwrap();
        fs::copy(&old, &destination).unwrap();
        storage.close().await;
        let mut storage = Storage::open(root, 100_000, 0).await.unwrap();
        let report = storage.repair_unknown_albums().await.unwrap();
        assert_eq!((report.moved, report.skipped, report.errors), (1, 0, 0));
        assert_eq!(
            storage.object_path("audio", &digest).await.unwrap(),
            root.join("9Lana/2024 - TURN OVER/Fixture Track.flac")
        );
        assert_eq!(fs::read(destination).unwrap(), bytes);
        assert!(!old.exists());
        assert_eq!(fs::read(cover).unwrap(), b"unregistered");
        assert_eq!(storage.repair_unknown_albums().await.unwrap().moved, 0);
    }

    #[tokio::test]
    async fn repair_skips_companion_lyrics_and_never_overwrites_collision() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut storage = Storage::open(root, 100_000, 0).await.unwrap();
        let (digest, bytes) = seed(&mut storage, root).await;
        let old = storage.object_path("audio", &digest).await.unwrap();
        let lyrics = old.with_extension("lrc");
        fs::write(&lyrics, b"manual lyrics").unwrap();
        let first = storage.repair_unknown_albums().await.unwrap();
        assert_eq!((first.moved, first.skipped, first.errors), (0, 1, 0));
        assert_eq!(fs::read(&old).unwrap(), bytes);
        assert_eq!(fs::read(&lyrics).unwrap(), b"manual lyrics");
        fs::remove_file(lyrics).unwrap();
        let occupied = resolve(root, "9Lana/2024 - TURN OVER/Fixture Track.flac").unwrap();
        fs::write(&occupied, b"another file").unwrap();
        let second = storage.repair_unknown_albums().await.unwrap();
        assert_eq!((second.moved, second.skipped, second.errors), (1, 0, 0));
        assert_eq!(fs::read(occupied).unwrap(), b"another file");
        assert_eq!(
            fs::read(storage.object_path("audio", &digest).await.unwrap()).unwrap(),
            bytes
        );
        assert!(!old.exists());
    }
}
