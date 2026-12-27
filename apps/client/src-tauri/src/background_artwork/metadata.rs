//! Profile-local display evidence: associate labels only with the exact bytes
//! used for the job. No network lookup or generation during history recovery.
use super::{bitmap, data_url, decode, digest, AuthClient, AuthError, ProfileScope};
use crate::library::{
    catalog::artwork, local_profile::hold_profile_scope, profile_db::open_database,
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use std::{
    io::Cursor,
    time::{SystemTime, UNIX_EPOCH},
};

const PAGE: i64 = 64;
static SCAN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Deserialize, Serialize, sqlx::FromRow)]
pub(crate) struct Label {
    kind: String,
    entity_id: String,
    title: String,
    album: Option<String>,
    artist: Option<String>,
}

fn bounded(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(240)
        .collect()
}
impl Label {
    fn normalized(mut self) -> Option<Self> {
        if !matches!(self.kind.as_str(), "recording" | "release" | "playlist")
            || self.entity_id.is_empty()
            || self.entity_id.len() > 256
        {
            return None;
        }
        self.title = bounded(&self.title);
        self.album = self.album.as_deref().map(bounded).filter(|s| !s.is_empty());
        self.artist = self
            .artist
            .as_deref()
            .map(bounded)
            .filter(|s| !s.is_empty());
        (!self.title.is_empty()).then_some(self)
    }
}

pub(super) fn thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = bitmap(bytes)?.thumbnail(96, 96);
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, image::ImageFormat::WebP).ok()?;
    let output = output.into_inner();
    (output.len() <= 32768).then_some(output)
}

async fn insert(
    db: &mut SqliteConnection,
    key: &str,
    label: Label,
    preview: Option<Vec<u8>>,
) -> Result<(), sqlx::Error> {
    let Some(label) = label.normalized() else {
        return Ok(());
    };
    sqlx::query("INSERT INTO background_artwork_labels(source_digest,kind,entity_id,title,album,artist) VALUES(?,?,?,?,?,?)
        ON CONFLICT(source_digest,kind,entity_id) DO UPDATE SET title=excluded.title,
        album=coalesce(excluded.album,background_artwork_labels.album),artist=coalesce(excluded.artist,background_artwork_labels.artist)")
        .bind(key).bind(label.kind).bind(label.entity_id).bind(label.title).bind(label.album).bind(label.artist).execute(&mut *db).await?;
    if let Some(preview) = preview {
        insert_preview(db, key, preview).await?;
    }
    Ok(())
}

pub(super) async fn insert_preview(
    db: &mut SqliteConnection,
    key: &str,
    preview: Vec<u8>,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT OR IGNORE INTO background_artwork_previews VALUES(?,?)")
        .bind(key)
        .bind(preview)
        .execute(db)
        .await?;
    Ok(())
}

pub(super) async fn remember(
    state: &AuthClient,
    scope: &ProfileScope,
    label: Label,
    bytes: &[u8],
) -> Result<(), AuthError> {
    let key = digest(bytes);
    let mut db = open_database(&scope.path).await?;
    let has_preview: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM background_artwork_previews WHERE source_digest=?)",
    )
    .bind(&key)
    .fetch_one(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let preview = if has_preview {
        None
    } else {
        let bytes = bytes.to_vec();
        tauri::async_runtime::spawn_blocking(move || thumbnail(&bytes))
            .await
            .ok()
            .flatten()
    };
    let _lease = hold_profile_scope(state, scope).await?;
    insert(&mut db, &key, label, preview)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)
}

const RECORDING_LABEL: &str = "SELECT 'recording' AS kind,a.recording_id AS entity_id,a.title,
    coalesce(json_extract(a.catalog_payload,'$.metadata.album_title'),json_extract(c.payload,'$.metadata.album_title')) AS album,
    coalesce(json_extract(a.catalog_payload,'$.metadata.artist_label'),json_extract(c.payload,'$.metadata.artist_label'),json_extract(a.catalog_payload,'$.artists[0].name'),json_extract(c.payload,'$.artists[0].name')) AS artist
    FROM managed_audio a LEFT JOIN cached_entities c ON c.kind='recording' AND c.entity_id=a.recording_id WHERE a.recording_id=?";

pub(super) async fn recording(
    state: &AuthClient,
    scope: &ProfileScope,
    id: &str,
    bytes: &[u8],
) -> Result<(), AuthError> {
    let mut db = open_database(&scope.path).await?;
    let mut label: Option<Label> = sqlx::query_as(RECORDING_LABEL)
        .bind(id)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    if let Some(label) = &mut label {
        fill_observation(&mut db, scope, label).await;
    }
    drop(db);
    if let Some(label) = label {
        remember(state, scope, label, bytes).await?;
    }
    Ok(())
}

async fn fill_observation(db: &mut SqliteConnection, scope: &ProfileScope, label: &mut Label) {
    if label.kind == "recording" && (label.album.is_none() || label.artist.is_none()) {
        if let Ok(Some(metadata)) =
            crate::library::catalog::display_metadata::read(db, scope.device, &label.entity_id)
                .await
        {
            if label.album.is_none() {
                label.album = metadata.album;
            }
            if label.artist.is_none() {
                label.artist = Some(metadata.artist);
            }
        }
    }
}

#[derive(sqlx::FromRow)]
struct ScanRow {
    cursor: String,
    kind: String,
    entity_id: String,
    title: String,
    album: Option<String>,
    artist: Option<String>,
}

const SCAN_SQL: &str = "WITH candidates AS (
    SELECT '0/'||a.recording_id AS cursor,'recording' AS kind,a.recording_id AS entity_id,a.title,
        coalesce(json_extract(a.catalog_payload,'$.metadata.album_title'),json_extract(c.payload,'$.metadata.album_title')) AS album,
        coalesce(json_extract(a.catalog_payload,'$.metadata.artist_label'),json_extract(c.payload,'$.metadata.artist_label'),json_extract(a.catalog_payload,'$.artists[0].name'),json_extract(c.payload,'$.artists[0].name')) AS artist
    FROM managed_audio a LEFT JOIN cached_entities c ON c.kind='recording' AND c.entity_id=a.recording_id
    UNION ALL SELECT '1/'||entity_id,'release',entity_id,json_extract(payload,'$.release.title'),NULL,json_extract(payload,'$.release.artists[0].name') FROM cached_entities WHERE kind='release'
    UNION ALL SELECT '2/'||entity_id,'recording',entity_id,json_extract(payload,'$.title'),json_extract(payload,'$.metadata.album_title'),coalesce(json_extract(payload,'$.metadata.artist_label'),json_extract(payload,'$.artists[0].name')) FROM cached_entities c WHERE kind='recording' AND NOT EXISTS(SELECT 1 FROM managed_audio a WHERE a.recording_id=c.entity_id)
) SELECT * FROM candidates WHERE cursor>? AND title IS NOT NULL AND length(title)>0 ORDER BY cursor LIMIT ?";

/// Recover legacy jobs in bounded local-only pages. Managed sidecars come first.
pub(super) async fn scan(state: &AuthClient, scope: &ProfileScope) -> Result<bool, AuthError> {
    let Ok(_scan) = SCAN.try_lock() else {
        return Ok(false);
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AuthError::UnexpectedResponse)?
        .as_secs() as i64;
    let mut db = open_database(&scope.path).await?;
    let (cursor, next_scan): (String, i64) = sqlx::query_as(
        "SELECT cursor,next_scan FROM background_artwork_label_scan WHERE singleton=1",
    )
    .fetch_one(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    if now < next_scan {
        return Ok(false);
    }
    let rows: Vec<ScanRow> = sqlx::query_as(SCAN_SQL)
        .bind(&cursor)
        .bind(PAGE)
        .fetch_all(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let more = rows.len() == PAGE as usize;
    let last = rows.last().map(|row| row.cursor.clone());
    drop(db);
    for row in rows {
        let key = format!("{}s/{}", row.kind, row.entity_id);
        let mut label = Label {
            kind: row.kind,
            entity_id: row.entity_id,
            title: row.title,
            album: row.album,
            artist: row.artist,
        };
        let mut db = open_database(&scope.path).await?;
        fill_observation(&mut db, scope, &mut label).await;
        let legacy: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT bytes FROM local_artwork_cache WHERE cache_key=? AND length(bytes)<=524288",
        )
        .bind(&key)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let observed: Vec<String> = if label.kind == "recording" {
            sqlx::query_scalar("SELECT DISTINCT display_cover FROM provider_observations WHERE device_id=? AND recording_id=? AND display_cover IS NOT NULL AND length(display_cover)<=700000 LIMIT 4")
                .bind(scope.device.to_string()).bind(&label.entity_id).fetch_all(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?
        } else {
            Vec::new()
        };
        drop(db);
        let local = artwork::local_image(state, scope, &key)
            .await?
            .as_deref()
            .and_then(decode);
        for bytes in local
            .into_iter()
            .chain(legacy)
            .chain(observed.iter().filter_map(|value| decode(value)))
        {
            remember(state, scope, label.clone(), &bytes).await?;
        }
    }
    let mut db = open_database(&scope.path).await?;
    let _lease = hold_profile_scope(state, scope).await?;
    sqlx::query("UPDATE background_artwork_label_scan SET cursor=?,next_scan=? WHERE singleton=1")
        .bind(if more {
            last.as_deref().unwrap_or("")
        } else {
            ""
        })
        .bind(if more { 0 } else { now + 1800 })
        .execute(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(more)
}

pub(super) async fn labels(
    db: &mut SqliteConnection,
    key: &str,
) -> Result<(Vec<Label>, i64, Option<String>), sqlx::Error> {
    let labels: Vec<Label> = sqlx::query_as("SELECT kind,entity_id,title,album,artist FROM background_artwork_labels WHERE source_digest=? ORDER BY CASE kind WHEN 'release' THEN 0 WHEN 'recording' THEN 1 ELSE 2 END,title,entity_id LIMIT 8").bind(key).fetch_all(&mut *db).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM background_artwork_labels WHERE source_digest=?")
            .bind(key)
            .fetch_one(&mut *db)
            .await?;
    let preview: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT bytes FROM background_artwork_previews WHERE source_digest=?")
            .bind(key)
            .fetch_optional(db)
            .await?;
    Ok((labels, count, preview.as_deref().map(data_url)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    async fn database() -> SqliteConnection {
        let mut db = SqliteConnection::connect(":memory:").await.unwrap();
        sqlx::raw_sql("CREATE TABLE managed_audio(recording_id TEXT PRIMARY KEY,title TEXT,catalog_payload TEXT);
            CREATE TABLE cached_entities(kind TEXT,entity_id TEXT,payload TEXT);
            INSERT INTO managed_audio VALUES('one','Track one','{\"metadata\":{\"album_title\":\"Album\",\"artist_label\":\"Artist\"}}');
            INSERT INTO cached_entities VALUES('release','album','{\"release\":{\"title\":\"Album\",\"artists\":[{\"name\":\"Artist\"}]}}');
            INSERT INTO cached_entities VALUES('recording','one','{\"title\":\"Track one\"}'),('recording','two','{\"title\":\"Track two\",\"metadata\":{\"album_title\":\"Album\"}}');")
            .execute(&mut db).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../migrations/0085_background_artwork_queue_metadata.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        db
    }

    fn image(color: u8) -> Vec<u8> {
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            120,
            120,
            image::Rgb([color, 0, 0]),
        ))
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
        output.into_inner()
    }

    #[tokio::test]
    async fn legacy_scan_uses_managed_track_then_release_then_cached_recording() {
        let mut db = database().await;
        let rows: Vec<ScanRow> = sqlx::query_as(SCAN_SQL)
            .bind("")
            .bind(10_i64)
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(
            rows.iter()
                .map(|row| row.cursor.as_str())
                .collect::<Vec<_>>(),
            vec!["0/one", "1/album", "2/two"]
        );
        assert_eq!(rows[0].album.as_deref(), Some("Album"));
        assert_eq!(rows[1].title, "Album");
        let label: Label = sqlx::query_as(RECORDING_LABEL)
            .bind("one")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(label.artist.as_deref(), Some("Artist"));
        let page: Vec<ScanRow> = sqlx::query_as(SCAN_SQL)
            .bind("0/one")
            .bind(1_i64)
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(page[0].cursor, "1/album");
    }

    #[tokio::test]
    async fn exact_source_groups_multiple_labels_and_keeps_unknown_images_unlabelled() {
        let mut db = database().await;
        let source = image(5);
        let key = digest(&source);
        let other = digest(&image(6));
        let preview = thumbnail(&source).unwrap();
        assert!(preview.len() <= 32768);
        let decoded = bitmap(&preview).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (96, 96));
        for (kind, id, title) in [
            ("recording", "one", "Track one"),
            ("recording", "two", "Track two"),
            ("release", "album", "Album"),
        ] {
            insert(
                &mut db,
                &key,
                Label {
                    kind: kind.into(),
                    entity_id: id.into(),
                    title: title.into(),
                    album: Some("Album".into()),
                    artist: None,
                },
                Some(preview.clone()),
            )
            .await
            .unwrap();
        }
        let (found, count, preview) = labels(&mut db, &key).await.unwrap();
        assert_eq!(count, 3);
        assert_eq!(found[0].title, "Album");
        assert!(found.iter().any(|label| label.title == "Track two"));
        assert!(preview.unwrap().starts_with("data:image/webp;base64,"));
        let (found, count, preview) = labels(&mut db, &other).await.unwrap();
        assert!(found.is_empty());
        assert_eq!(count, 0);
        assert!(preview.is_none());
        let mut separate = database().await;
        assert_eq!(labels(&mut separate, &key).await.unwrap().1, 0);
    }
}
