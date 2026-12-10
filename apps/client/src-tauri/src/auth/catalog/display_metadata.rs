//! Profile-local presentation hints tied to a resolved provider source.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::{sync_snapshot::open_database, AuthClient, AuthError};
use crate::music::MusicProvider;

use super::external::{hold_profile_scope, profile_scope, ProfileScope};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DisplayMetadata {
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: Option<String>,
    pub(crate) artwork_url: Option<String>,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

impl DisplayMetadata {
    fn validated(mut self) -> Option<Self> {
        if !valid_text(&self.title, 300) || !valid_text(&self.artist, 128) {
            return None;
        }
        self.album = self.album.filter(|album| valid_text(album, 300));
        self.artwork_url = self
            .artwork_url
            .filter(|url| super::artwork::discovery::trusted(url).is_some());
        Some(self)
    }
}

pub(crate) async fn save(
    db: &mut SqliteConnection,
    device: Uuid,
    provider: MusicProvider,
    key: &str,
    metadata: DisplayMetadata,
) -> Result<(), sqlx::Error> {
    let Some(metadata) = metadata.validated() else {
        return Ok(());
    };
    let payload = serde_json::to_string(&metadata)
        .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    sqlx::query(
        "UPDATE provider_observations SET display_cover=CASE
            WHEN json_extract(display_metadata,'$.artwork_url') IS ? THEN display_cover ELSE NULL END,
         display_metadata=? WHERE device_id=? AND provider=? AND external_key=?",
    )
    .bind(&metadata.artwork_url)
    .bind(payload)
    .bind(device.to_string())
    .bind(provider.as_str())
    .bind(key)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: &str,
) -> Result<Option<DisplayMetadata>, sqlx::Error> {
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT display_metadata FROM provider_observations
         WHERE device_id=? AND recording_id=? AND display_metadata IS NOT NULL
         ORDER BY json_extract(display_metadata,'$.album') IS NULL, operation_id LIMIT 1",
    )
    .bind(device.to_string())
    .bind(recording)
    .fetch_optional(db)
    .await?;
    Ok(payload
        .and_then(|payload| serde_json::from_str::<DisplayMetadata>(&payload).ok())
        .and_then(DisplayMetadata::validated))
}

#[cfg(windows)]
pub(crate) async fn cached_placement(
    db: &mut SqliteConnection,
    recording: &str,
) -> Result<Option<(String, String)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT r.entity_id, json_extract(r.payload,'$.release.title')
         FROM cached_entities r, json_each(r.payload,'$.tracks') t
         WHERE r.kind='release' AND json_extract(t.value,'$.recording_id')=?
         ORDER BY CASE json_extract(r.payload,'$.release.type')
                    WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
                  r.entity_id LIMIT 1",
    )
    .bind(recording)
    .fetch_optional(db)
    .await
}

// Recover metadata for existing observations when the original discovery
// result is seen again. Match the exact previously resolved provider source.
pub(crate) async fn recover_search(
    scope: &ProfileScope,
    state: &AuthClient,
    result: &serde_json::Value,
) -> Result<(), AuthError> {
    let _lease = hold_profile_scope(state, scope).await?;
    let mut db = open_database(&scope.path).await?;
    let Some(tracks) = result.get("tracks").and_then(serde_json::Value::as_array) else {
        return Ok(());
    };
    for track in tracks {
        let (Some(id), Some(artist), Some(title), Some(duration)) = (
            track["id"].as_str(),
            track["artist"]["name"].as_str(),
            track["title"].as_str(),
            track["duration_ms"].as_u64(),
        ) else {
            continue;
        };
        let Ok(key) = serde_json::to_string(&(id, artist, title, duration)) else {
            continue;
        };
        let payload: Option<String> = sqlx::query_scalar(
            "SELECT payload FROM discovery_source_hints WHERE candidate_key=?",
        )
        .bind(key)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let Some(source) = payload
            .and_then(|payload| serde_json::from_str::<crate::music::ExternalTrack>(&payload).ok())
        else {
            continue;
        };
        save(
            &mut db,
            scope.device,
            source.provider,
            &source.external_id,
            DisplayMetadata {
                title: title.to_owned(),
                artist: artist.to_owned(),
                album: track["album"]["title"].as_str().map(str::to_owned),
                artwork_url: track["album"]["artwork"].as_str().map(str::to_owned),
            },
        )
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    Ok(())
}

pub(crate) async fn artwork(
    state: &AuthClient,
    images: &super::artwork::discovery::DiscoveryArtwork,
    recording: Uuid,
) -> Result<Option<String>, AuthError> {
    let scope = profile_scope(state).await?;
    let (url, cover) = {
        let _lease = hold_profile_scope(state, &scope).await?;
        let mut db = open_database(&scope.path).await?;
        let metadata = read(&mut db, scope.device, &recording.to_string())
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let Some(url) = metadata.and_then(|value| value.artwork_url) else {
            return Ok(None);
        };
        let cover: Option<String> = sqlx::query_scalar(
            "SELECT display_cover FROM provider_observations WHERE device_id=? AND recording_id=?
             AND json_extract(display_metadata,'$.artwork_url')=? AND display_cover IS NOT NULL LIMIT 1",
        )
        .bind(scope.device.to_string())
        .bind(recording.to_string())
        .bind(&url)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        (url, cover)
    };
    if cover.is_some() {
        return Ok(cover);
    }
    let Some(url_parsed) = super::artwork::discovery::trusted(&url) else {
        return Ok(None);
    };
    let cover = images.get(url_parsed).await;
    let _lease = hold_profile_scope(state, &scope).await?;
    if let Some(image) = &cover {
        let mut db = open_database(&scope.path).await?;
        sqlx::query(
            "UPDATE provider_observations SET display_cover=? WHERE device_id=? AND recording_id=?
             AND json_extract(display_metadata,'$.artwork_url')=?",
        )
        .bind(image)
        .bind(scope.device.to_string())
        .bind(recording.to_string())
        .bind(url)
        .execute(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    Ok(cover)
}
