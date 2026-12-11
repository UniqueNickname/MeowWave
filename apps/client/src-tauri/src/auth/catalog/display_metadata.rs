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
    pub(crate) discovery_id: Option<String>,
    pub(crate) artist_id: Option<String>,
    pub(crate) album_id: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) artwork_url: Option<String>,
    #[serde(skip_serializing)]
    pub(crate) cover_data: Option<String>,
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

impl DisplayMetadata {
    fn validated(mut self) -> Option<Self> {
        if !valid_text(&self.title, 300) || !valid_text(&self.artist, 128) {
            return None;
        }
        let valid_id = |id: &String| {
            (1..=20).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit())
        };
        self.discovery_id = self.discovery_id.filter(valid_id);
        self.artist_id = self.artist_id.filter(valid_id);
        self.album_id = self.album_id.filter(valid_id);
        self.album = self.album.filter(|album| valid_text(album, 300));
        self.artwork_url = self
            .artwork_url
            .filter(|url| super::artwork::discovery::trusted(url).is_some());
        self.cover_data = self.cover_data.filter(|image| {
            self.artwork_url.is_some() && super::artwork::discovery::valid_data_url(image)
        });
        Some(self)
    }
}

fn metadata_payload(metadata: &DisplayMetadata) -> Result<String, sqlx::Error> {
    let mut payload =
        serde_json::to_value(metadata).map_err(|error| sqlx::Error::Encode(Box::new(error)))?;
    if let Some(fields) = payload.as_object_mut() {
        fields.retain(|_, value| !value.is_null());
    }
    Ok(payload.to_string())
}

async fn recover_known_id(
    db: &mut SqliteConnection,
    device: Uuid,
    metadata: &DisplayMetadata,
) -> Result<(), sqlx::Error> {
    let Some(id) = &metadata.discovery_id else {
        return Ok(());
    };
    sqlx::query(
        "UPDATE provider_observations SET display_cover=CASE
            WHEN ? IS NULL OR json_extract(display_metadata,'$.artwork_url') IS ? THEN display_cover ELSE NULL END,
         display_metadata=json_patch(display_metadata,?)
         WHERE device_id=? AND json_extract(display_metadata,'$.discovery_id')=?",
    )
    .bind(&metadata.artwork_url)
    .bind(&metadata.artwork_url)
    .bind(metadata_payload(metadata)?)
    .bind(device.to_string())
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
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
    let payload = metadata_payload(&metadata)?;
    sqlx::query(
        "UPDATE provider_observations SET display_cover=CASE
            WHEN ? IS NOT NULL THEN ?
            WHEN ? IS NULL OR json_extract(display_metadata,'$.artwork_url') IS ? THEN display_cover ELSE NULL END,
         display_metadata=json_patch(coalesce(display_metadata,'{}'),?) WHERE device_id=? AND provider=? AND external_key=?",
    )
    .bind(&metadata.cover_data)
    .bind(&metadata.cover_data)
    .bind(&metadata.artwork_url)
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
        "WITH RECURSIVE linked(id) AS (
           SELECT ?2 UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
           ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         )
         SELECT display_metadata FROM provider_observations
         WHERE device_id=?1 AND recording_id IN (SELECT id FROM linked) AND display_metadata IS NOT NULL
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
        let Some(metadata) = (DisplayMetadata {
            title: title.to_owned(),
            artist: artist.to_owned(),
            discovery_id: Some(id.to_owned()),
            artist_id: track["artist"]["id"].as_str().map(str::to_owned),
            album_id: track["album"]["id"].as_str().map(str::to_owned),
            album: track["album"]["title"].as_str().map(str::to_owned),
            artwork_url: track["album"]["artwork"].as_str().map(str::to_owned),
            cover_data: None,
        })
        .validated() else {
            continue;
        };
        // A persisted discovery ID is a stronger identity than a temporary
        // source hint, which can expire or be evicted between app launches.
        recover_known_id(&mut db, scope.device, &metadata)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
        let Ok(key) = serde_json::to_string(&(id, artist, title, duration)) else {
            continue;
        };
        let payload: Option<String> =
            sqlx::query_scalar("SELECT payload FROM discovery_source_hints WHERE candidate_key=?")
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
            metadata,
        )
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    Ok(())
}

// Return exact identity aliases, not title-only guesses.
#[cfg(windows)]
pub(crate) async fn identity_keys(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?2 UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
           ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         ), observations AS (
           SELECT provider,external_key,display_metadata FROM provider_observations
           WHERE device_id=?1 AND recording_id IN (SELECT id FROM linked)
         )
         SELECT 'external:' || provider || ':' || external_key FROM observations
         UNION SELECT 'discovery:' || json_extract(display_metadata,'$.discovery_id')
         FROM observations WHERE json_extract(display_metadata,'$.discovery_id') IS NOT NULL
         UNION SELECT 'discovery:' || json_extract(h.candidate_key,'$[0]')
         FROM observations o JOIN discovery_source_hints h
         ON json_extract(h.payload,'$.provider')=o.provider
         AND json_extract(h.payload,'$.external_id')=o.external_key
         WHERE json_valid(h.candidate_key) AND json_extract(h.candidate_key,'$[0]') IS NOT NULL",
    )
    .bind(device.to_string())
    .bind(recording)
    .fetch_all(db)
    .await
}

#[cfg(windows)]
pub(crate) async fn recovery_query(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?2 UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
           ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         )
         SELECT substr(json_extract(h.candidate_key,'$[1]') || ' ' ||
                       json_extract(h.candidate_key,'$[2]'),1,200)
         FROM provider_observations o JOIN discovery_source_hints h
         ON json_extract(h.payload,'$.provider')=o.provider
         AND json_extract(h.payload,'$.external_id')=o.external_key
         WHERE o.device_id=?1 AND o.recording_id IN (SELECT id FROM linked) AND json_valid(h.candidate_key)
         ORDER BY h.observed_at DESC LIMIT 1",
    )
    .bind(device.to_string())
    .bind(recording)
    .fetch_optional(db)
    .await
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

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::auth::catalog::observations;

    #[tokio::test]
    async fn presentation_metadata_is_local_and_bound_to_the_resolved_source() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profile.sqlite");
        let mut db = open_database(&path).await.unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4().to_string();
        for key in ["123", "456"] {
            observations::insert(
                &mut db,
                device,
                MusicProvider::Hitmoz,
                key,
                "Song",
                Some(180_000),
            )
            .await
            .unwrap();
        }
        save(
            &mut db,
            device,
            MusicProvider::Hitmoz,
            "123",
            DisplayMetadata {
                title: "Song".into(),
                artist: "Artist".into(),
                discovery_id: Some("789".into()),
                artist_id: None,
                album_id: None,
                album: Some("Album".into()),
                artwork_url: Some("https://cdn-images.dzcdn.net/images/cover/a.jpg".into()),
                cover_data: Some("data:image/jpeg;base64,/9j/".into()),
            },
        )
        .await
        .unwrap();
        sqlx::query("UPDATE provider_observations SET recording_id=? WHERE external_key='123'")
            .bind(&recording)
            .execute(&mut db)
            .await
            .unwrap();
        drop(db);
        let mut db = open_database(&path).await.unwrap();
        let metadata = read(&mut db, device, &recording).await.unwrap().unwrap();
        assert_eq!(metadata.album.as_deref(), Some("Album"));
        assert_eq!(metadata.artist, "Artist");
        assert!(metadata.artist_id.is_none());
        let mut metadata = metadata;
        metadata.artist_id = Some("12".into());
        metadata.album_id = Some("34".into());
        recover_known_id(&mut db, Uuid::new_v4(), &metadata)
            .await
            .unwrap();
        assert!(read(&mut db, device, &recording)
            .await
            .unwrap()
            .unwrap()
            .artist_id
            .is_none());
        recover_known_id(&mut db, device, &metadata)
            .await
            .unwrap();
        let keys = identity_keys(&mut db, device, &recording).await.unwrap();
        assert!(keys.contains(&"discovery:789".to_owned()));
        assert!(keys.contains(&"external:hitmoz:123".to_owned()));
        assert!(!keys.contains(&"external:hitmoz:456".to_owned()));
        save(
            &mut db,
            device,
            MusicProvider::Hitmoz,
            "123",
            DisplayMetadata {
                title: "Song".into(),
                artist: "Artist".into(),
                discovery_id: None,
                artist_id: None,
                album_id: None,
                album: None,
                artwork_url: None,
                cover_data: None,
            },
        )
        .await
        .unwrap();
        let recovered = read(&mut db, device, &recording).await.unwrap().unwrap();
        assert_eq!(recovered.album.as_deref(), Some("Album"));
        assert_eq!(recovered.discovery_id.as_deref(), Some("789"));
        assert_eq!(recovered.artist_id.as_deref(), Some("12"));
        assert_eq!(recovered.album_id.as_deref(), Some("34"));
        assert!(read(&mut db, Uuid::new_v4(), &recording)
            .await
            .unwrap()
            .is_none());
        let (published, cover): (String, String) = sqlx::query_as(
            "SELECT payload,display_cover FROM provider_observations WHERE external_key='123'",
        )
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert!(!published.contains("Album"));
        assert_eq!(cover, "data:image/jpeg;base64,/9j/");
    }
}
