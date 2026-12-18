use std::path::Path;

use serde::Deserialize;
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};

use super::super::proposals::valid_label;

#[derive(Deserialize)]
struct Selector {
    snapshot_id: String,
}

#[derive(Deserialize)]
struct Manifest {
    snapshot_id: String,
    format_version: u32,
    state: String,
}

#[derive(sqlx::FromRow)]
pub(super) struct Row {
    pub title: String,
    pub artist_id: Option<String>,
    pub artist_display: Option<String>,
    pub album_id: Option<String>,
    pub album_display: Option<String>,
    pub duration_ms: Option<i64>,
    pub explicit: Option<bool>,
    pub isrc: Option<String>,
}

pub(in crate::catalog) struct Snapshot {
    pub(in crate::catalog) db: SqliteConnection,
    pub id: String,
}

impl Snapshot {
    pub async fn open(root: &Path) -> Option<Self> {
        use tokio::io::AsyncReadExt;
        let mut bytes = Vec::new();
        tokio::fs::File::open(root.join("current.json"))
            .await
            .ok()?
            .take(512)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() >= 512 {
            return None;
        }
        let id = serde_json::from_slice::<Selector>(&bytes).ok()?.snapshot_id;
        if id.len() != 64
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        let mut db = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(root.join(format!("catalog-{id}.sqlite")))
                .read_only(true)
                .create_if_missing(false)
                .pragma("trusted_schema", "OFF"),
        )
        .await
        .ok()?;
        let application: i64 = sqlx::query_scalar("PRAGMA application_id")
            .fetch_one(&mut db)
            .await
            .ok()?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut db)
            .await
            .ok()?;
        if application != 0x4D574343 || version != 1 {
            return None;
        }
        let manifest: String = sqlx::query_scalar(
            "SELECT CASE WHEN length(value) <= 16384 THEN value END FROM manifest WHERE singleton=1",
        ).fetch_one(&mut db).await.ok()?;
        let manifest: Manifest = serde_json::from_str(&manifest).ok()?;
        if manifest.snapshot_id != id || manifest.format_version != 1 || manifest.state != "ready" {
            return None;
        }
        Some(Self { db, id })
    }

    pub(super) async fn track(&mut self, id: &str) -> Result<Option<Row>, sqlx::Error> {
        let row = sqlx::query_as::<_, Row>(
            "SELECT t.title, a.external_id AS artist_id, t.artist_display, l.external_id AS album_id,
                    t.album_display, t.duration_ms, t.explicit, t.isrc
             FROM track t LEFT JOIN artist a ON a.id=t.artist_id LEFT JOIN album l ON l.id=t.album_id
             WHERE t.external_id=?",
        ).bind(id).fetch_optional(&mut self.db).await?;
        Ok(row
            .filter(|row| valid_label(&row.title, 300))
            .map(|mut row| {
                row.artist_display = row.artist_display.filter(|value| valid_label(value, 300));
                row.album_display = row.album_display.filter(|value| valid_label(value, 300));
                row.artist_id = row
                    .artist_id
                    .filter(|value| super::valid_external_id(value));
                row.album_id = row.album_id.filter(|value| super::valid_external_id(value));
                row.duration_ms = row.duration_ms.filter(|value| *value > 0);
                row.isrc = row
                    .isrc
                    .filter(|value| super::super::proposals::valid_isrc(value));
                row
            }))
    }

    pub async fn unique_isrc(&mut self, isrc: &str) -> Result<bool, sqlx::Error> {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM (SELECT 1 FROM track WHERE isrc=? LIMIT 2)")
                .bind(isrc)
                .fetch_one(&mut self.db)
                .await?;
        Ok(count == 1)
    }
}
