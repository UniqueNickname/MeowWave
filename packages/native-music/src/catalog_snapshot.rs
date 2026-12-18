// Shared reader for the immutable catalog format; no user data or network access.
use std::path::Path;

pub mod browse;
pub mod signals;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotError {
    Unavailable,
    Invalid,
    Incompatible,
}

use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};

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
pub struct Row {
    pub title: String,
    pub artist_id: Option<String>,
    pub artist_display: Option<String>,
    pub album_id: Option<String>,
    pub album_display: Option<String>,
    pub duration_ms: Option<i64>,
    pub explicit: Option<bool>,
    pub isrc: Option<String>,
}

pub struct Snapshot {
    pub db: SqliteConnection,
    pub id: String,
    pub bytes: u64,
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
        if !valid_generation(&id) {
            return None;
        }
        Self::open_file(&root.join(format!("catalog-{id}.sqlite")), Some(&id))
            .await
            .ok()
    }

    /// Open an existing immutable catalog without copying or writing its files.
    pub async fn open_file(path: &Path, expected: Option<&str>) -> Result<Self, SnapshotError> {
        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|_| SnapshotError::Unavailable)?;
        if !metadata.is_file() {
            return Err(SnapshotError::Unavailable);
        }
        let mut db = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(path)
                .read_only(true)
                .immutable(true)
                .create_if_missing(false)
                .pragma("trusted_schema", "OFF")
                .pragma("query_only", "ON"),
        )
        .await
        .map_err(|_| SnapshotError::Invalid)?;
        let application: i64 = sqlx::query_scalar("PRAGMA application_id")
            .fetch_one(&mut db)
            .await
            .map_err(|_| SnapshotError::Invalid)?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&mut db)
            .await
            .map_err(|_| SnapshotError::Invalid)?;
        if application != 0x4D574343 || version != 1 {
            return Err(SnapshotError::Incompatible);
        }
        let manifest: String = sqlx::query_scalar(
            "SELECT CASE WHEN length(value) <= 16384 THEN value END FROM manifest WHERE singleton=1",
        ).fetch_one(&mut db).await.map_err(|_| SnapshotError::Invalid)?;
        let manifest: Manifest =
            serde_json::from_str(&manifest).map_err(|_| SnapshotError::Invalid)?;
        if manifest.format_version != 1 {
            return Err(SnapshotError::Incompatible);
        }
        if !valid_generation(&manifest.snapshot_id)
            || expected.is_some_and(|value| value != manifest.snapshot_id)
            || manifest.state != "ready"
        {
            return Err(SnapshotError::Invalid);
        }
        Ok(Self {
            db,
            id: manifest.snapshot_id,
            bytes: metadata.len(),
        })
    }

    pub async fn track(&mut self, id: &str) -> Result<Option<Row>, sqlx::Error> {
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
                row.artist_id = row.artist_id.filter(|value| valid_external_id(value));
                row.album_id = row.album_id.filter(|value| valid_external_id(value));
                row.duration_ms = row.duration_ms.filter(|value| *value > 0);
                row.isrc = row.isrc.filter(|value| valid_isrc(value));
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

pub fn valid_external_id(value: &str) -> bool {
    value.len() == 22 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn valid_generation(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_label(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

pub fn valid_isrc(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && bytes[5..].iter().all(u8::is_ascii_digit)
}

impl Snapshot {
    /// Bounded schema/query probes, not an integrity walk over the entire snapshot.
    pub async fn validate_browse(&mut self) -> Result<(), SnapshotError> {
        browse::search(&mut self.db, None, "\"meowwave-validation-probe\"*", None)
            .await
            .map_err(|_| SnapshotError::Invalid)?;
        for kind in [
            browse::EntityKind::Artist,
            browse::EntityKind::Release,
            browse::EntityKind::Recording,
        ] {
            match browse::read_page(&mut self.db, kind, "0000000000000000000000", None, 1).await {
                Ok(_) | Err(browse::BrowseError::Missing) => {}
                Err(_) => return Err(SnapshotError::Invalid),
            }
        }
        Ok(())
    }
}
