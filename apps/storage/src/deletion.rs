//! Drain local readers and delete only known managed paths. A lost ACK is safe.
use std::{fs, io};

use reqwest::Client;
use serde::Deserialize;
use serde_json::json;

use super::{
    connection::{decode, server_origin, Credentials},
    safe_metadata, Result, Storage,
};

#[derive(Default)]
pub(super) struct Deletion {
    completed_id: Option<String>,
}

#[derive(Deserialize)]
struct Reply {
    removal: Option<Removal>,
}

#[derive(Deserialize)]
struct Removal {
    id: String,
    object_key: String,
    size_bytes: i64,
    audio: bool,
    artwork: bool,
}

impl Deletion {
    pub(super) async fn step(
        &mut self,
        storage: &Storage,
        client: &Client,
        credentials: &Credentials,
    ) -> Result<()> {
        let endpoint = server_origin(&credentials.server)?.join("/v1/storage/deletions")?;
        let response = client
            .post(endpoint)
            .bearer_auth(&credentials.credential)
            .json(&json!({
                "generation": credentials.generation,
                "completed_id": self.completed_id,
            }))
            .send()
            .await
            .map_err(|_| "deletion request failed")?;
        if !response.status().is_success() {
            return Err("deletion request rejected".into());
        }
        let reply: Reply = decode(response).await?;
        self.completed_id = None;
        let Some(removal) = reply.removal else {
            return Ok(());
        };
        // Do not disrupt active transfers; retry on the next media cycle.
        let Ok(_exclusive) = storage.read_slots.clone().try_acquire_many_owned(4) else {
            return Ok(());
        };
        let orphan = !removal.audio && !removal.artwork;
        for (kind, linked) in [("audio", removal.audio), ("artwork", removal.artwork)] {
            if linked || orphan {
                storage
                    .delete_managed(kind, &removal.object_key, removal.size_bytes)
                    .await?;
            }
        }
        self.completed_id = Some(removal.id);
        Ok(())
    }
}

impl Storage {
    async fn delete_managed(&self, kind: &str, digest: &str, size: i64) -> Result<()> {
        let path = self.object_path(kind, digest).await?;
        let stored: Option<i64> = sqlx::query_scalar(
            "SELECT size_bytes FROM staged_objects WHERE kind = ? AND digest = ?",
        )
        .bind(kind)
        .bind(digest)
        .fetch_optional(&self.database)
        .await?;
        match safe_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(metadata) if metadata.is_file() && stored == Some(size) => {
                fs::remove_file(&path)?;
                #[cfg(unix)]
                fs::File::open(path.parent().ok_or("invalid object path")?)?.sync_all()?;
            }
            Ok(_) => return Err("refusing removal of unregistered or unsafe path".into()),
        }
        if stored.is_some() {
            self.record(kind, digest, size, "missing").await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[tokio::test]
    async fn removes_only_registered_objects_and_replays_missing_file() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        fs::write(&source, b"abc").unwrap();
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let mut storage = Storage::open(root.path(), 100, 0).await.unwrap();
        storage.stage(Kind::Audio, &source, digest).await.unwrap();
        let path = storage.object_path("audio", digest).await.unwrap();
        assert!(storage.delete_managed("audio", digest, 4).await.is_err());
        assert!(path.exists());
        storage.delete_managed("audio", digest, 3).await.unwrap();
        storage.delete_managed("audio", digest, 3).await.unwrap();
        assert!(!path.exists());
        assert!(source.exists());
        fs::write(&path, b"abc").unwrap();
        sqlx::query("DELETE FROM staged_objects")
            .execute(&storage.database)
            .await
            .unwrap();
        assert!(storage.delete_managed("audio", digest, 3).await.is_err());
        assert!(path.exists());
    }
}
