//! Audio search credits are independent of release/album file placement.
use sqlx::{Sqlite, Transaction};

use crate::auth::AuthFailure;

const ALIAS_LIMIT: usize = 6;

#[derive(Default)]
pub(super) struct Identity {
    pub(super) artist: Option<String>,
    pub(super) aliases: Vec<String>,
}

fn label(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && value.chars().count() <= 200 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

pub(super) async fn search_identity(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
) -> Result<Identity, AuthFailure> {
    let Some(recording) = recording else {
        return Ok(Identity::default());
    };
    // Guests, recommendation hints and compilation album artists are not
    // sufficient identity evidence for a new audio descriptor.
    let primary: Option<(String, String, String)> = sqlx::query_as(
        "SELECT c.artist_id, coalesce(m.canonical_id,c.artist_id), a.name
         FROM recording_credits c
         JOIN artists a ON a.id=c.artist_id
         LEFT JOIN artist_identity_members m ON m.member_id=c.artist_id
         WHERE c.recording_id=? AND c.role='credited'
         ORDER BY c.position LIMIT 1",
    )
    .bind(recording)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((credited, canonical, name)) = primary else {
        return Ok(Identity::default());
    };
    let Some(artist) = label(&name) else {
        return Ok(Identity::default());
    };
    // Only confirmed members of this particular artist identity and explicit
    // catalog aliases may add search evidence. Another credited performer is
    // not an alias of the first artist, even on a collaboration.
    let candidates: Vec<String> = sqlx::query_scalar(
        "WITH members(id) AS (
           SELECT ?1 UNION SELECT ?2
           UNION SELECT member_id FROM artist_identity_members WHERE canonical_id=?2
         )
         SELECT value FROM (
           SELECT a.name AS value, 0 AS priority FROM artists a WHERE a.id=?2
           UNION ALL
           SELECT a.name, 1 FROM artists a JOIN members m ON m.id=a.id
           UNION ALL
           SELECT n.value, 2 FROM names n JOIN members m ON m.id=n.entity_id
           WHERE n.kind='artist' AND n.name_kind='alias'
             AND n.origin IN ('manual_override','musicbrainz')
         ) ORDER BY priority,value LIMIT 32",
    )
    .bind(credited)
    .bind(canonical)
    .fetch_all(&mut **tx)
    .await?;
    let mut aliases = Vec::new();
    for candidate in candidates.iter().filter_map(|value| label(value)) {
        if candidate.eq_ignore_ascii_case(&artist)
            || aliases
                .iter()
                .any(|alias: &String| alias.eq_ignore_ascii_case(&candidate))
        {
            continue;
        }
        aliases.push(candidate);
        if aliases.len() >= ALIAS_LIMIT {
            break;
        }
    }
    Ok(Identity {
        artist: Some(artist),
        aliases,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::{
        source_resolution::storage_search_plan, ExternalTrack, MusicProvider,
    };
    use sqlx::{Connection, SqliteConnection};

    #[tokio::test]
    async fn compilation_search_uses_primary_recording_credit_and_verified_aliases() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE recordings (id TEXT PRIMARY KEY, merged_to TEXT);
             CREATE TABLE artists (id TEXT PRIMARY KEY, name TEXT);
             CREATE TABLE recording_credits (recording_id TEXT, position INT, artist_id TEXT, role TEXT);
             CREATE TABLE artist_identity_members (member_id TEXT, canonical_id TEXT);
             CREATE TABLE names (kind TEXT,entity_id TEXT,value TEXT,name_kind TEXT,origin TEXT);
             CREATE TABLE release_groups (id TEXT PRIMARY KEY, type TEXT);
             CREATE TABLE releases (id TEXT PRIMARY KEY, group_id TEXT, title TEXT, release_date TEXT);
             CREATE TABLE release_tracks (release_id TEXT, recording_id TEXT, disc INT, position INT);
             CREATE TABLE release_credits (release_id TEXT, position INT, artist_id TEXT);
             CREATE TABLE recording_sources (id TEXT, recording_id TEXT);
             CREATE TABLE storage_source_observations (source_id TEXT, placement TEXT, observed_at INT);
             CREATE TABLE catalog_track_metadata (recording_id TEXT, metadata TEXT);
             INSERT INTO recordings VALUES ('track',NULL),('guest-only',NULL),('uncredited',NULL);
             INSERT INTO artists VALUES ('primary','Synthetic Artist'),('canonical','Canonical Artist'),
                ('other','Collaborator'),('guest','Guest'),('various','Various Artists');
             INSERT INTO artist_identity_members VALUES ('primary','canonical');
             INSERT INTO recording_credits VALUES ('track',1,'guest','guest'),
                ('track',2,'primary','credited'),('track',3,'other','credited'),
                ('guest-only',1,'guest','guest');
             INSERT INTO names VALUES
                ('artist','canonical','Approved Alias','alias','manual_override'),
                ('artist','primary','Catalog Alias','alias','musicbrainz'),
                ('artist','primary','Unverified Nickname','alias','provider_observation'),
                ('artist','other','Other Alias','alias','musicbrainz');
             INSERT INTO release_groups VALUES ('group','album');
             INSERT INTO releases VALUES ('release','group','Compilation',NULL);
             INSERT INTO release_tracks VALUES ('release','track',1,1);
             INSERT INTO release_credits VALUES ('release',1,'various');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let mut tx = db.begin().await.unwrap();
        let placement = super::super::placement(&mut tx, Some("track"), None)
            .await
            .unwrap();
        assert_eq!(placement.artist.as_deref(), Some("Various Artists"));
        let identity = search_identity(&mut tx, Some("track")).await.unwrap();
        assert_eq!(identity.artist.as_deref(), Some("Synthetic Artist"));
        assert_eq!(
            identity.aliases,
            ["Canonical Artist", "Approved Alias", "Catalog Alias"]
        );
        let plan = storage_search_plan(
            identity.artist.as_deref().unwrap(),
            "Synthetic Song",
            180_000,
            &identity.aliases,
        )
        .unwrap();
        for (artist, expected) in [
            ("Synthetic Artist", true),
            ("Canonical Artist", true),
            ("Approved Alias", true),
            ("Catalog Alias", true),
            ("Various Artists", false),
            ("Collaborator", false),
            ("Guest", false),
            ("Unverified Nickname", false),
        ] {
            let candidate = ExternalTrack {
                provider: MusicProvider::Soundcloud,
                external_id: "123".into(),
                title: "Synthetic Song".into(),
                channel: None,
                artists: vec![artist.into()],
                duration_ms: Some(180_000),
            };
            assert_eq!(plan.matches(&candidate), expected, "{artist}");
        }
        for recording in [None, Some("guest-only"), Some("uncredited")] {
            let missing = search_identity(&mut tx, recording).await.unwrap();
            assert!(missing.artist.is_none());
            assert!(missing.aliases.is_empty());
        }
    }
}
