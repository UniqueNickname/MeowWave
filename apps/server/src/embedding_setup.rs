//! Operator-only setup of a verified Windows analyzer package.
use std::{error::Error, path::Path};

use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;
use uuid::Uuid;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Definition {
    id: String,
    name: String,
    version: String,
    dim: i64,
    artifact_digest: String,
    license: String,
    manifest: Value,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Definition {
    fn validate(&self) -> Result<()> {
        Uuid::parse_str(&self.id)?;
        if self.name.trim().is_empty()
            || self.version.trim().is_empty()
            || self.license.trim().is_empty()
            || !(1..=2048).contains(&self.dim)
            || !digest(&self.artifact_digest)
            || self.manifest["runtime"] != "onnxruntime"
            || !self.manifest["windows"]["runner_sha256"]
                .as_str()
                .is_some_and(digest)
            || !self.manifest["windows"]["onnxruntime_sha256"]
                .as_str()
                .is_some_and(digest)
        {
            return Err("Invalid Windows analyzer model definition".into());
        }
        Ok(())
    }
}

async fn existing_database(path: &Path) -> Result<SqlitePool> {
    if !path.is_file() {
        return Err("Server database not found; check MEOWWAVE_DB_PATH".into());
    }
    Ok(meowwave_server::open_database(path).await?)
}

pub async fn devices(path: &Path) -> Result<()> {
    let db = existing_database(path).await?;
    let rows: Vec<(String, String, String, bool, i64)> = sqlx::query_as(
        "SELECT u.username, d.name, d.id,
            EXISTS(SELECT 1 FROM embedding_analysis_trusted_devices t
                WHERE t.user_id = d.user_id AND t.device_id = d.id),
            (SELECT count(*) FROM device_availability a
                WHERE a.user_id = d.user_id AND a.device_id = d.id AND a.state = 'available')
         FROM devices d JOIN users u ON u.id = d.user_id
         WHERE d.platform = 'windows' AND d.revoked_at IS NULL AND u.status = 'active'
         ORDER BY d.last_seen DESC",
    )
    .fetch_all(&db)
    .await?;
    if rows.is_empty() {
        return Err("No active Windows devices. Sign in to the client first.".into());
    }
    for (user, name, id, trusted, ready) in rows {
        println!("{id}  {user} / {name}  trusted={trusted}  available={ready}");
    }
    db.close().await;
    Ok(())
}

pub async fn setup(path: &Path, definition: &Path, device: &str) -> Result<()> {
    let device = Uuid::parse_str(device)?.to_string();
    if std::fs::metadata(definition)?.len() > 64 * 1024 {
        return Err("Model definition is too large".into());
    }
    let model: Definition = serde_json::from_slice(&std::fs::read(definition)?)?;
    model.validate()?;
    let db = existing_database(path).await?;
    register(&db, &model, &device).await?;
    let vectors: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM embeddings WHERE model_id = ? AND version = ? AND trust = 1",
    )
    .bind(&model.id)
    .bind(&model.version)
    .fetch_one(&db)
    .await?;
    println!(
        "Model {} allowed; device {} trusted; verified vectors: {}",
        model.version, device, vectors
    );
    db.close().await;
    Ok(())
}

async fn register(db: &SqlitePool, model: &Definition, device: &str) -> Result<()> {
    model.validate()?;
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let user: String = sqlx::query_scalar(
        "SELECT d.user_id FROM devices d JOIN users u ON u.id = d.user_id
         WHERE d.id = ? AND d.platform = 'windows' AND d.revoked_at IS NULL
           AND u.status = 'active'",
    )
    .bind(device)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or("Device is not an active Windows device")?;
    let other: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM embedding_models
         WHERE status = 'allowed' AND json_extract(manifest, '$.runtime') = 'onnxruntime'
           AND id <> ?)",
    )
    .bind(&model.id)
    .fetch_one(&mut *tx)
    .await?;
    if other {
        return Err(
            "Another Windows model is already allowed; migration requires an explicit decision"
                .into(),
        );
    }
    type StoredModel = (String, String, i64, String, String, String, String);
    let existing: Option<StoredModel> = sqlx::query_as(
        "SELECT name, version, dim, artifact_digest, license, manifest, status
         FROM embedding_models WHERE id = ?",
    )
    .bind(&model.id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((name, version, dim, artifact, license, manifest, status)) = existing {
        if name != model.name
            || version != model.version
            || dim != model.dim
            || artifact != model.artifact_digest
            || license != model.license
            || serde_json::from_str::<Value>(&manifest)? != model.manifest
            || status == "disabled"
        {
            return Err("Registered model differs or is disabled; use the original bundle".into());
        }
        if status == "candidate" {
            sqlx::query(
                "UPDATE embedding_models SET status = 'allowed', updated_at = unixepoch() * 1000
                 WHERE id = ?",
            )
            .bind(&model.id)
            .execute(&mut *tx)
            .await?;
        }
    } else {
        sqlx::query(
            "INSERT INTO embedding_models
                (id, name, version, dim, artifact_digest, license, manifest, status, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'allowed', unixepoch() * 1000, unixepoch() * 1000)",
        )
        .bind(&model.id)
        .bind(&model.name)
        .bind(&model.version)
        .bind(model.dim)
        .bind(&model.artifact_digest)
        .bind(&model.license)
        .bind(model.manifest.to_string())
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO embedding_analysis_trusted_devices (user_id, device_id) VALUES (?, ?)
         ON CONFLICT(user_id, device_id) DO NOTHING",
    )
    .bind(user)
    .bind(device)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn setup_is_idempotent_and_does_not_trust_other_devices_or_replace_models() {
        let temp = tempfile::tempdir().unwrap();
        let db = meowwave_server::open_database(&temp.path().join("test.sqlite"))
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at) VALUES ('u', 'Owner', 'owner', 'unused', 'admin', 'active', 1, 0, 0)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO devices (id, user_id, name, platform, last_seen, revoked_at) VALUES
             ('w', 'u', 'PC', 'windows', 0, NULL),
             ('a', 'u', 'Phone', 'android', 0, NULL),
             ('r', 'u', 'Old PC', 'windows', 0, 1)",
        )
        .execute(&db)
        .await
        .unwrap();
        let mut model = Definition {
            id: Uuid::new_v4().to_string(),
            name: "CLAP".into(),
            version: "1".into(),
            dim: 512,
            artifact_digest: "a".repeat(64),
            license: "Apache-2.0".into(),
            manifest: json!({
                "runtime": "onnxruntime",
                "windows": {
                    "runner_sha256": "b".repeat(64),
                    "onnxruntime_sha256": "c".repeat(64)
                }
            }),
        };
        assert!(register(&db, &model, "a").await.is_err());
        assert!(register(&db, &model, "r").await.is_err());
        for _ in 0..2 {
            register(&db, &model, "w").await.unwrap();
        }
        model.dim = 256;
        assert!(register(&db, &model, "w").await.is_err());
        let devices: Vec<String> =
            sqlx::query_scalar("SELECT device_id FROM embedding_analysis_trusted_devices")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(devices, vec!["w".to_string()]);
        let dim: i64 = sqlx::query_scalar("SELECT dim FROM embedding_models")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(dim, 512);
    }
}
