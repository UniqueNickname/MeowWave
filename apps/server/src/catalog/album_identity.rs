use serde_json::Value;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{
    auth::{now_ms, AuthFailure},
    metadata::deezer::DiscoveryAlbum,
};

use super::{artist_identity, release_sync, search_key};

pub(super) async fn existing(
    database: &mut SqliteConnection,
    provider_id: &str,
) -> Result<Option<Value>, AuthFailure> {
    let release: Option<String> = sqlx::query_scalar(
        "SELECT release_id FROM discovery_album_identities WHERE discovery_id=?",
    )
    .bind(provider_id)
    .fetch_optional(&mut *database)
    .await?;
    match release {
        Some(id) => Ok(Some(response(database, &id).await?)),
        None => Ok(None),
    }
}

async fn response(database: &mut SqliteConnection, id: &str) -> Result<Value, AuthFailure> {
    let raw = release_sync::payload(database, id).await?;
    let projection: Value = serde_json::from_str(&raw).map_err(|_| AuthFailure::Unavailable)?;
    projection
        .get("release")
        .cloned()
        .ok_or(AuthFailure::Unavailable)
}

pub(super) async fn import(
    database: &mut SqliteConnection,
    album: DiscoveryAlbum,
) -> Result<Value, AuthFailure> {
    if let Some(release) = existing(database, &album.id).await? {
        return Ok(release);
    }
    let kind = album
        .release_type
        .as_deref()
        .filter(|kind| matches!(*kind, "album" | "ep" | "single"))
        .ok_or(AuthFailure::Validation)?;
    let artist = match album.artist {
        Some(artist) => Some(artist_identity::import(database, artist).await?),
        None if meowwave_native_music::discovery_id::Entity::Album
            .khinsider_key(&album.id)
            .is_some() =>
        {
            None
        }
        None => return Err(AuthFailure::Validation),
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let group_id = Uuid::new_v4().to_string();
    let release_id = Uuid::new_v4().to_string();
    let date = album
        .release_date
        .filter(|date| date != "0000-00-00" && !date.ends_with("-00"));
    let precision = if date.is_some() { "day" } else { "unknown" };
    sqlx::query(
        "INSERT INTO release_groups (id,title,sort_key,type,first_date,date_precision,created_at)
         VALUES (?,?,?,?,?,?,?)",
    )
    .bind(&group_id)
    .bind(&album.title)
    .bind(search_key(&album.title))
    .bind(kind)
    .bind(&date)
    .bind(precision)
    .bind(now)
    .execute(&mut *database)
    .await?;
    sqlx::query(
        "INSERT INTO releases (id,group_id,title,release_date,date_precision,revision)
         VALUES (?,?,?,?,?,1)",
    )
    .bind(&release_id)
    .bind(&group_id)
    .bind(&album.title)
    .bind(&date)
    .bind(precision)
    .execute(&mut *database)
    .await?;
    if let Some(artist) = artist {
        sqlx::query("INSERT INTO release_credits VALUES (?,1,?,?,'')")
            .bind(&release_id)
            .bind(&artist.id)
            .bind(&artist.name)
            .execute(&mut *database)
            .await?;
    }
    sqlx::query(
        "INSERT INTO discovery_album_identities (discovery_id,release_id,artwork) VALUES (?,?,?)",
    )
    .bind(&album.id)
    .bind(&release_id)
    .bind(&album.artwork)
    .execute(&mut *database)
    .await?;
    // The provider page supplies the track list. Never manufacture recordings
    // or claim a verified audio match merely to save an album.
    release_sync::publish(database, &release_id, now).await?;
    response(database, &release_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;

    #[tokio::test]
    async fn repeated_import_preserves_album_identity_without_creating_recordings() {
        let directory = tempfile::tempdir().unwrap();
        let database = crate::open_database(&directory.path().join("albums.sqlite"))
            .await
            .unwrap();
        let album = DiscoveryAlbum {
            import_track_count: None,
            id: "456".into(),
            title: "Example Album".into(),
            artist: Some(DiscoveryArtist {
                id: "123".into(),
                name: "Example Artist".into(),
                artwork: None,
                release_count: None,
            }),
            artwork: Some("https://cdn-images.dzcdn.net/images/cover/test/250x250.jpg".into()),
            release_date: Some("2021-03-19".into()),
            release_type: Some("album".into()),
        };
        let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let first = import(&mut tx, album.clone()).await.unwrap();
        let second = import(&mut tx, album).await.unwrap();
        assert_eq!(first, second);
        assert_eq!(first["discovery_id"], "456");
        assert_eq!(first["artists"][0]["name"], "Example Artist");
        assert!(first["group_id"]
            .as_str()
            .is_some_and(|id| Uuid::parse_str(id).is_ok()));
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM recordings")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(count, 0);
        tx.commit().await.unwrap();
    }
}
