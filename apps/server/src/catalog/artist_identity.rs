use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{
    auth::{now_ms, AuthFailure},
    metadata::deezer::DiscoveryArtist,
};

#[derive(Clone, Debug, Deserialize, Serialize, sqlx::FromRow)]
pub(crate) struct ArtistIdentity {
    pub(crate) id: String,
    pub(crate) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) artwork: Option<String>,
}

pub(crate) async fn get(
    database: &mut SqliteConnection,
    id: &str,
) -> Result<ArtistIdentity, AuthFailure> {
    let root = super::artist_identity_groups::canonical(database, id).await?;
    sqlx::query_as(
        "SELECT a.id,a.name,d.discovery_id,d.artwork FROM canonical_artist_display_names a
         LEFT JOIN discovery_artist_identities d ON d.artist_id=a.id WHERE a.id=?",
    )
    .bind(root.as_deref().unwrap_or(id))
    .fetch_optional(database)
    .await?
    .ok_or(AuthFailure::ArtistNotFound)
}

pub(super) async fn by_discovery(
    database: &mut SqliteConnection,
    id: &str,
) -> Result<Option<ArtistIdentity>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT a.id,a.name,d.discovery_id,d.artwork FROM canonical_discovery_artist_identities d
         JOIN canonical_artist_display_names a ON a.id=d.artist_id WHERE d.discovery_id=?",
    )
    .bind(id)
    .fetch_optional(database)
    .await?)
}

pub(super) async fn import(
    database: &mut SqliteConnection,
    artist: DiscoveryArtist,
) -> Result<ArtistIdentity, AuthFailure> {
    if !meowwave_native_music::discovery_id::Entity::Artist.valid(&artist.id) {
        return Err(AuthFailure::Validation);
    }
    if let Some(mut identity) = by_discovery(database, &artist.id).await? {
        if identity.artwork.is_none() && artist.artwork.is_some() {
            sqlx::query(
                "UPDATE discovery_artist_identities SET artwork = ? WHERE discovery_id = ?",
            )
            .bind(&artist.artwork)
            .bind(&artist.id)
            .execute(&mut *database)
            .await?;
            identity.artwork = artist.artwork;
        }
        return Ok(identity);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,?,?,?)")
        .bind(&id)
        .bind(&artist.name)
        .bind(super::search_key(&artist.name))
        .bind(now_ms().ok_or(AuthFailure::Unavailable)?)
        .execute(&mut *database)
        .await?;
    sqlx::query(
        "INSERT INTO discovery_artist_identities (discovery_id,artist_id,artwork) VALUES (?,?,?)",
    )
    .bind(&artist.id)
    .bind(&id)
    .bind(&artist.artwork)
    .execute(&mut *database)
    .await?;
    get(database, &id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn merged_name_prefers_confirmed_latin_spelling_without_mutating_identity() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open_database(&directory.path().join("artist.sqlite"))
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        let fixture = |id: &str, name: &str| DiscoveryArtist {
            id: id.to_owned(),
            name: name.to_owned(),
            artwork: None,
            release_count: None,
        };
        let canonical = import(&mut tx, fixture("10", "幻音")).await.unwrap();
        let latin = import(&mut tx, fixture("mc-b-20", "Sān-Z")).await.unwrap();
        let mixed = import(&mut tx, fixture("ne-b-30", "幻音Z")).await.unwrap();
        let unrelated = import(&mut tx, fixture("11", "Unverified Name"))
            .await
            .unwrap();
        for member in [&latin, &mixed] {
            sqlx::query("INSERT INTO artist_identity_members VALUES(?,?,1,'{}',1)")
                .bind(&member.id)
                .bind(&canonical.id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let profile = get(&mut tx, &canonical.id).await.unwrap();
        assert_eq!(profile.id, canonical.id);
        assert_eq!(profile.name, "Sān-Z");
        let redirected = by_discovery(&mut tx, "ne-b-30").await.unwrap().unwrap();
        assert_eq!(redirected.id, canonical.id);
        assert_eq!(redirected.name, "Sān-Z");

        let recording = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES(?,'Fixture','fixture','master',1,1)")
            .bind(&recording)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO recording_credits(recording_id,position,artist_id,role) VALUES(?,0,?,'credited')")
            .bind(&recording)
            .bind(&mixed.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let track = crate::catalog::resolve_track(&mut tx, &recording)
            .await
            .unwrap()
            .unwrap();
        let track = serde_json::to_value(track).unwrap();
        assert_eq!(track["artists"][0]["id"], canonical.id);
        assert_eq!(track["artists"][0]["name"], "Sān-Z");
        assert_eq!(
            get(&mut tx, &unrelated.id).await.unwrap().name,
            "Unverified Name"
        );
        let raw: String = sqlx::query_scalar("SELECT name FROM artists WHERE id=?")
            .bind(&canonical.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(raw, "幻音");
        let raw: String = sqlx::query_scalar("SELECT name FROM artists WHERE id=?")
            .bind(&latin.id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(raw, "Sān-Z");

        sqlx::query("INSERT INTO admin_artist_profiles(artist_id,display_name) VALUES(?,?)")
            .bind(&canonical.id)
            .bind("Явное имя")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(get(&mut tx, &canonical.id).await.unwrap().name, "Явное имя");
        sqlx::query("DELETE FROM admin_artist_profiles WHERE artist_id=?")
            .bind(&canonical.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM artist_identity_members WHERE member_id=?")
            .bind(&latin.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(get(&mut tx, &canonical.id).await.unwrap().name, "幻音");
        assert_eq!(get(&mut tx, &latin.id).await.unwrap().name, "Sān-Z");
    }

    #[tokio::test]
    async fn same_stage_name_and_alias_do_not_bind_different_deezer_artists() {
        let root = tempfile::tempdir().unwrap();
        let database = crate::open_database(&root.path().join("catalog.sqlite"))
            .await
            .unwrap();
        let mut tx = database.begin().await.unwrap();
        let fixture = |id: &str, name: &str| DiscoveryArtist {
            id: id.to_owned(),
            name: name.to_owned(),
            artwork: None,
            release_count: None,
        };
        let first = import(&mut tx, fixture("10", "Becko")).await.unwrap();
        let other = import(&mut tx, fixture("11", "Becko")).await.unwrap();
        let original = import(&mut tx, fixture("10", "ベッコ")).await.unwrap();
        assert_ne!(first.id, other.id);
        assert_eq!(original.id, first.id);
        assert_eq!(original.name, "Becko");
        assert_eq!(
            by_discovery(&mut tx, "11").await.unwrap().unwrap().id,
            other.id
        );
    }
}
