//! Presentation of already confirmed groups; never feeds identity proof.
use std::collections::{BTreeMap, BTreeSet};

use sqlx::SqlitePool;

use crate::{
    auth::AuthFailure,
    catalog::artist_identity_groups as groups,
    metadata::deezer::{DiscoveryArtist, DiscoveryResult},
};

pub(in crate::catalog::metadata_api::discovery) async fn apply(
    database: &SqlitePool,
    result: &mut DiscoveryResult,
) -> Result<(), AuthFailure> {
    // A cached page may contain guest credits whose group changed after the
    // page was built. Refresh exact provider routes while leaving UUID routes
    // and all source names/IDs untouched in the persisted snapshot.
    let mut keys: BTreeSet<String> = result
        .canonical_artists
        .keys()
        .filter(|key| groups::artist_source(key).is_some())
        .cloned()
        .collect();
    let credits = result
        .artists
        .iter()
        .chain(result.tracks.iter().flat_map(|track| {
            std::iter::once(&track.artist).chain(track.contributors.iter().flatten())
        }))
        .chain(
            result
                .albums
                .iter()
                .chain(
                    result
                        .tracks
                        .iter()
                        .filter_map(|track| track.album.as_ref()),
                )
                .filter_map(|album| album.artist.as_ref()),
        );
    keys.extend(
        credits
            .map(|artist| artist.id.as_str())
            .filter(|id| groups::artist_source(id).is_some())
            .take(120)
            .map(str::to_owned),
    );
    if !keys.is_empty() {
        let ids: Vec<_> = keys.iter().map(String::as_str).collect();
        let mut connection = database.acquire().await?;
        let routes = groups::resolve_keys(&mut connection, &ids).await?;
        result
            .canonical_artists
            .retain(|key, _| !keys.contains(key));
        result.canonical_artists.extend(routes);
    }
    if result.canonical_artists.is_empty() {
        return Ok(());
    }
    let roots = serde_json::to_string(&result.canonical_artists.values().collect::<Vec<_>>())
        .map_err(|_| AuthFailure::Unavailable)?;
    let names: BTreeMap<String, String> = sqlx::query_as(
        "SELECT a.id,a.name FROM canonical_artist_display_names a
         WHERE a.id IN (SELECT value FROM json_each(?))
           AND EXISTS (SELECT 1 FROM artist_identity_members WHERE canonical_id=a.id)",
    )
    .bind(roots)
    .fetch_all(database)
    .await?
    .into_iter()
    .collect();
    let routes = &result.canonical_artists;
    let rename = |artist: &mut DiscoveryArtist| {
        let root = routes.get(&artist.id).unwrap_or(&artist.id);
        if let Some(name) = names.get(root) {
            artist.name.clone_from(name);
        }
    };
    for artist in &mut result.artists {
        rename(artist);
    }
    for album in &mut result.albums {
        if let Some(artist) = &mut album.artist {
            rename(artist);
        }
    }
    for track in &mut result.tracks {
        rename(&mut track.artist);
        for credit in track.contributors.iter_mut().flatten() {
            rename(credit);
        }
        if let Some(artist) = track.album.as_mut().and_then(|album| album.artist.as_mut()) {
            rename(artist);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn presentation_uses_confirmed_group_name_but_preserves_source_credit_ids() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open_database(&directory.path().join("presentation.sqlite"))
            .await
            .unwrap();
        sqlx::raw_sql(
            "INSERT INTO artists (id,name,sort_key,created_at) VALUES
                ('root','幻音','幻音',1), ('member','Sān-Z','sān-z',2),
                ('other','Unverified','unverified',0);
             INSERT INTO artist_identity_members VALUES ('member','root',1,'{}',1);
             INSERT INTO discovery_artist_identities(discovery_id,artist_id) VALUES
                ('ne-b-10','root'), ('mc-b-20','member'), ('11','other');",
        )
        .execute(&db)
        .await
        .unwrap();
        let artist = |id: &str, name: &str| json!({"id":id,"name":name,"artwork":null});
        let mut result: DiscoveryResult = serde_json::from_value(json!({
            "artists": [artist("ne-b-10","幻音"), artist("11","Unverified")],
            "albums": [],
            "tracks": [{
                "id":"100", "title":"Fixture", "artist":artist("ne-b-10","幻音"),
                "contributors":[artist("mc-b-20","Sān-Z"), artist("11","Unverified")],
                "album":null, "duration_ms":1000, "explicit":null
            }],
            "partial":false, "next_offset":null,
            "canonical_artists":{"ne-b-10":"root","mc-b-20":"root","11":"other"}
        }))
        .unwrap();
        let snapshot = result.clone();
        apply(&db, &mut result).await.unwrap();
        assert_eq!(result.artists[0].name, "Sān-Z");
        assert_eq!(result.artists[0].id, "ne-b-10");
        assert_eq!(result.artists[1].name, "Unverified");
        assert_eq!(result.tracks[0].artist.name, "Sān-Z");
        assert_eq!(result.tracks[0].artist.id, "ne-b-10");
        let contributors = result.tracks[0].contributors.as_ref().unwrap();
        assert_eq!(contributors[0].name, "Sān-Z");
        assert_eq!(contributors[0].id, "mc-b-20");
        assert_eq!(contributors[1].name, "Unverified");

        // Replay exactly the original cached payload after a manual split.
        sqlx::query("DELETE FROM artist_identity_members WHERE member_id='member'")
            .execute(&db)
            .await
            .unwrap();
        let mut replay = snapshot;
        apply(&db, &mut replay).await.unwrap();
        assert_eq!(replay.artists[0].name, "幻音");
        assert_eq!(replay.tracks[0].artist.name, "幻音");
        assert_eq!(replay.canonical_artists["mc-b-20"], "member");
        assert_eq!(
            replay.tracks[0].contributors.as_ref().unwrap()[0].name,
            "Sān-Z"
        );
    }
}
