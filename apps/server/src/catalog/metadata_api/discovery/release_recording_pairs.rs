//! Ephemeral, exact album-scoped proof. Never changes recording IDs or audio.
use super::*;
use crate::catalog::{
    artist_evidence::search_cards::{track_title_label, MAX_TRACKS},
    artist_identity_groups as groups,
};
use crate::metadata::deezer::{DiscoveryTrack, ReleaseRecordingPairs};
use meowwave_native_music::{discovery_id::Entity, provider_registry::central::SourceOperation};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};
use std::collections::{BTreeMap, BTreeSet};

type Edge = (String, String, String, String, String, i64);

fn source(id: &str) -> Option<SourceId> {
    match Entity::Album.scoped(id) {
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        None if Entity::Album.valid(id) => Some(SourceId::Deezer),
        _ => None,
    }
}

async fn active_edge(db: &mut SqliteConnection, id: &str) -> Option<Edge> {
    let source_id = source(id)?;
    // Direct current edge only: do not infer recording identity transitively
    // or from mere album-card suppression. Revoked/reparented groups fail.
    let rows: Vec<Edge> = sqlx::query_as(
        "SELECT r.first_release_id,r.second_release_id,r.first_artist_key,
                r.second_artist_key,r.artist_id,r.revision
         FROM artist_release_decisions r
         JOIN canonical_discovery_artist_identities a ON a.discovery_id=r.first_artist_key
         JOIN canonical_discovery_artist_identities b ON b.discovery_id=r.second_artist_key
         WHERE (r.first_release_id=? OR r.second_release_id=?) AND r.active=1
           AND a.artist_id=r.artist_id AND b.artist_id=r.artist_id
           AND NOT EXISTS (SELECT 1 FROM artist_identity_refusals f
             WHERE f.first_discovery_id=min(r.first_artist_key,r.second_artist_key)
             AND f.second_discovery_id=max(r.first_artist_key,r.second_artist_key))
           AND (r.provenance='admin' OR NOT EXISTS (
             SELECT 1 FROM artist_release_auto_rejections x WHERE x.artist_id=r.artist_id
             AND x.first_release_id=r.first_release_id AND x.second_release_id=r.second_release_id))
         LIMIT 32",
    )
    .bind(id)
    .bind(id)
    .fetch_all(db)
    .await
    .ok()?;
    if rows.len() == 32 {
        return None;
    }
    let mut peers = rows.into_iter().filter(|row| {
        let other = if row.0 == id { &row.1 } else { &row.0 };
        source(other).is_some_and(|s| s != source_id)
    });
    let edge = peers.next()?;
    peers.next().is_none().then_some(edge)
}

fn full_page(page: &DiscoveryResult, id: &str, artist: &str) -> bool {
    let [album] = page.albums.as_slice() else {
        return false;
    };
    let mut seen = BTreeSet::new();
    !page.partial
        && page.next_offset.is_none()
        && album.id == id
        && album.artist.as_ref().is_some_and(|a| a.id == artist)
        && album.import_track_count == Some(page.tracks.len() as u64)
        && (1..=MAX_TRACKS).contains(&page.tracks.len())
        && page.tracks.iter().all(|track| {
            track.album.as_ref().is_some_and(|album| album.id == id)
                && Entity::Track.valid(&track.id)
                && Entity::Track.scoped(&track.id) == Entity::Album.scoped(id)
                && seen.insert(&track.id)
        })
}

fn same_track(a: &DiscoveryTrack, b: &DiscoveryTrack) -> bool {
    !track_title_label(&a.title).is_empty()
        && track_title_label(&a.title) == track_title_label(&b.title)
        && a.duration_ms > 0
        && b.duration_ms > 0
        && a.duration_ms.abs_diff(b.duration_ms) <= 1_500
        && !a.explicit.zip(b.explicit).is_some_and(|(x, y)| x != y)
}

fn unique_at_position(a: &[DiscoveryTrack], b: &[DiscoveryTrack], i: usize) -> bool {
    same_track(&a[i], &b[i])
        && a.iter().filter(|x| same_track(x, &b[i])).count() == 1
        && b.iter().filter(|x| same_track(&a[i], x)).count() == 1
}

fn prioritized_positions(
    own: &[String],
    peer: &[String],
    materialized: &BTreeSet<String>,
) -> Vec<usize> {
    let mut positions: Vec<_> = (0..own.len()).collect();
    positions.sort_by_key(|i| {
        (
            !materialized.contains(&peer[*i]),
            !materialized.contains(&own[*i]),
            *i,
        )
    });
    positions
}

async fn positions_to_check(
    catalog: &Catalog,
    own: &[DiscoveryTrack],
    peer: &[DiscoveryTrack],
) -> Option<Vec<usize>> {
    let ids = |rows: &[DiscoveryTrack]| {
        rows.iter()
            .map(|track| crate::catalog::recommendation_artists::discovery_recording_id(&track.id))
            .collect::<Vec<_>>()
    };
    let (own, peer) = (ids(own), ids(peer));
    let mut query = QueryBuilder::<Sqlite>::new("SELECT id FROM recordings WHERE id IN (");
    let mut values = query.separated(",");
    for id in own.iter().chain(&peer) {
        values.push_bind(id);
    }
    values.push_unseparated(")");
    let materialized = query
        .build_query_scalar::<String>()
        .fetch_all(&catalog.database)
        .await
        .ok()?
        .into_iter()
        .collect();
    Some(prioritized_positions(&own, &peer, &materialized))
}

fn credits(
    track: &DiscoveryTrack,
    roots: &BTreeMap<String, String>,
) -> Option<(String, BTreeSet<String>)> {
    let contributors = track.contributors.as_ref()?;
    let primary = roots.get(&track.artist.id)?.clone();
    let mut ids = BTreeSet::new();
    ids.insert(primary.clone());
    for artist in contributors {
        ids.insert(roots.get(&artist.id)?.clone());
    }
    Some((primary, ids))
}

async fn enabled(catalog: &Catalog) -> bool {
    crate::source_policy::server_rules(&catalog.database)
        .await
        .is_some_and(|policy| {
            policy.allows(SourceOperation::Metadata, SourceId::Deezer)
                && policy.allows(SourceOperation::Metadata, SourceId::Monochrome)
        })
}

async fn read_edge(catalog: &Catalog, id: &str) -> Option<Edge> {
    let mut db = catalog.database.acquire().await.ok()?;
    active_edge(&mut db, id).await
}

pub(super) async fn attach(catalog: &Catalog, id: &str, result: &mut DiscoveryResult) {
    if source(id).is_none() {
        return;
    }
    // Empty snapshot explicitly supersedes any previously displayed proof.
    result.verified_release_recording_pairs = Some(ReleaseRecordingPairs {
        release_id: id.into(),
        peer_release_id: None,
        pairs: BTreeMap::new(),
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    if let Ok(Some(proof)) =
        tokio::time::timeout_at(deadline, prove(catalog, id, result, deadline)).await
    {
        result.verified_release_recording_pairs = Some(proof);
    }
}

async fn prove(
    catalog: &Catalog,
    id: &str,
    result: &DiscoveryResult,
    outer_deadline: tokio::time::Instant,
) -> Option<ReleaseRecordingPairs> {
    if !enabled(catalog).await {
        return None;
    }
    let edge = read_edge(catalog, id).await?;
    let (own_artist, other_id, other_artist) = if edge.0 == id {
        (&edge.2, &edge.1, &edge.3)
    } else {
        (&edge.3, &edge.0, &edge.2)
    };
    if !full_page(result, id, own_artist) {
        return None;
    }
    let peer = Box::pin(search_source(
        catalog,
        source(other_id)?,
        DiscoveryQuery {
            scope: Scope::Release,
            id: Some(other_id.clone()),
            q: None,
            offset: 0,
        },
    ))
    .await
    .ok()?;
    if !full_page(&peer, other_id, other_artist) || result.tracks.len() != peer.tracks.len() {
        return None;
    }
    let (mono_page, deezer_page) = if source(id)? == SourceId::Monochrome {
        (result, &peer)
    } else {
        (&peer, result)
    };
    let (mono, deezer) = (&mono_page.tracks, &deezer_page.tracks);
    let deezer_provider = catalog.discovery.as_ref()?;
    let deadline = (tokio::time::Instant::now() + Duration::from_secs(8))
        .min(outer_deadline - Duration::from_secs(1));
    let mut confirmed = Vec::new();
    // A user opens this page to reuse files already imported under the peer.
    // Attempts for those exact materialized IDs must precede unknown tracks,
    // even when a bounded provider request budget cuts the scan short.
    let positions = positions_to_check(catalog, &result.tracks, &peer.tracks).await?;
    for i in positions {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        let Some(mono_code) = mono_page.complete_release_credits.get(&mono[i].id) else {
            continue;
        };
        if !unique_at_position(mono, deezer, i) {
            continue;
        }
        // The exact track endpoint supplies the complete Deezer credits and
        // recording code; missing metadata cannot establish this pair.
        let Ok(Ok((detail, code))) = tokio::time::timeout_at(
            deadline,
            deezer_provider.release_pair_credit_evidence(&deezer[i].id),
        )
        .await
        else {
            continue;
        };
        if !same_track(&deezer[i], &detail)
            || detail.album.as_ref().map(|album| &album.id)
                != deezer[i].album.as_ref().map(|album| &album.id)
            || !same_track(&mono[i], &detail)
        {
            continue;
        }
        if code
            .as_ref()
            .zip(mono_code.as_ref())
            .is_some_and(|(a, b)| a != b)
        {
            continue;
        }
        confirmed.push((&mono[i], detail));
    }
    // Collect complete identity roots once, after all network operations.
    let keys: BTreeSet<_> = confirmed
        .iter()
        .flat_map(|(a, b)| {
            [*a, b].into_iter().flat_map(|track| {
                std::iter::once(track.artist.id.as_str()).chain(
                    track
                        .contributors
                        .iter()
                        .flatten()
                        .map(|artist| artist.id.as_str()),
                )
            })
        })
        .collect();
    let keys: Vec<_> = keys.into_iter().collect();
    let mut db = catalog.database.acquire().await.ok()?;
    if active_edge(&mut db, id).await.as_ref() != Some(&edge) {
        return None;
    }
    let roots = groups::resolve_keys(&mut db, &keys).await.ok()?;
    drop(db);
    if !enabled(catalog).await {
        return None;
    }
    let pairs = confirmed
        .iter()
        .filter_map(|(a, b)| {
            let ca = credits(a, &roots)?;
            let cb = credits(b, &roots)?;
            if ca != cb {
                return None;
            }
            let (left, right) = if source(id) == Some(SourceId::Monochrome) {
                (&a.id, &b.id)
            } else {
                (&b.id, &a.id)
            };
            Some((left.clone(), right.clone()))
        })
        .collect();
    Some(ReleaseRecordingPairs {
        release_id: id.into(),
        peer_release_id: Some(other_id.clone()),
        pairs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::DiscoveryArtist;

    fn track(id: &str, title: &str, artist: &str) -> DiscoveryTrack {
        let artist = DiscoveryArtist {
            id: artist.into(),
            name: "Synthetic artist".into(),
            artwork: None,
            release_count: None,
        };
        DiscoveryTrack {
            id: id.into(),
            title: title.into(),
            artist: artist.clone(),
            contributors: Some(vec![artist]),
            album: None,
            duration_ms: 100_000,
            explicit: Some(false),
            search_aliases: None,
        }
    }

    #[tokio::test]
    async fn direct_edge_is_revoked_by_rejection_refusal_or_membership_change() {
        use sqlx::Connection;
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE artist_release_decisions(first_release_id TEXT, second_release_id TEXT,
               first_artist_key TEXT, second_artist_key TEXT, artist_id TEXT, revision INTEGER,
               active INTEGER, provenance TEXT);
             CREATE TABLE canonical_discovery_artist_identities(discovery_id TEXT,artist_id TEXT);
             CREATE TABLE artist_release_auto_rejections(artist_id TEXT,first_release_id TEXT,second_release_id TEXT);
             CREATE TABLE artist_identity_refusals(first_discovery_id TEXT,second_discovery_id TEXT);
             INSERT INTO canonical_discovery_artist_identities VALUES ('31','root'),('mc-b-31','root');
             INSERT INTO artist_release_decisions VALUES ('20','mc-a-20','31','mc-b-31','root',0,1,'verified');",
        )
        .execute(&mut db).await.unwrap();
        assert_eq!(
            active_edge(&mut db, "20").await,
            active_edge(&mut db, "mc-a-20").await
        );
        assert!(active_edge(&mut db, "20").await.is_some());
        sqlx::query("UPDATE artist_release_decisions SET active=0")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(active_edge(&mut db, "20").await.is_none());
        sqlx::query("UPDATE artist_release_decisions SET active=1")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO artist_release_auto_rejections VALUES('root','20','mc-a-20')")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(active_edge(&mut db, "20").await.is_none());
        sqlx::query("UPDATE artist_release_decisions SET provenance='admin',revision=1")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(active_edge(&mut db, "20").await.is_some());
        sqlx::query("INSERT INTO artist_identity_refusals VALUES('31','mc-b-31')")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(active_edge(&mut db, "20").await.is_none());
        sqlx::query("DELETE FROM artist_identity_refusals")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("UPDATE canonical_discovery_artist_identities SET artist_id='different' WHERE discovery_id='mc-b-31'").execute(&mut db).await.unwrap();
        assert!(active_edge(&mut db, "20").await.is_none());
    }

    #[test]
    fn exact_pairs_must_be_reciprocal_and_at_same_position() {
        let a = vec![
            track("mc-t-1", "Intro (Game ver.)", "mc-b-1"),
            track("mc-t-2", "Outro", "mc-b-1"),
        ];
        let mut b = vec![
            track("1", "Intro (Game Version)", "1"),
            track("2", "Outro", "1"),
        ];
        assert!(unique_at_position(&a, &b, 0));
        b[1].title = b[0].title.clone();
        assert!(!unique_at_position(&a, &b, 0));
        b[1].title = "Outro".into();
        b.swap(0, 1);
        assert!(!unique_at_position(&a, &b, 0));
        b.swap(0, 1);
        b[0].explicit = Some(true);
        assert!(!unique_at_position(&a, &b, 0));
    }

    #[test]
    fn already_materialized_later_peer_tracks_are_checked_first() {
        let own = (0..62).map(|i| format!("own-{i}")).collect::<Vec<_>>();
        let peer = (0..62).map(|i| format!("peer-{i}")).collect::<Vec<_>>();
        let known = BTreeSet::from(["peer-56".into(), "peer-42".into(), "own-0".into()]);
        let positions = prioritized_positions(&own, &peer, &known);
        assert_eq!(&positions[..3], &[42, 56, 0]);
        assert_eq!(positions.len(), 62);
    }

    #[test]
    fn complete_credits_require_verified_roots_not_display_names() {
        let a = track("mc-t-1", "Intro", "mc-b-1");
        let mut b = track("1", "Intro", "1");
        let mut roots = BTreeMap::from([
            ("mc-b-1".into(), "root-a".into()),
            ("1".into(), "root-b".into()),
        ]);
        assert_ne!(credits(&a, &roots), credits(&b, &roots));
        roots.insert("1".into(), "root-a".into());
        assert_eq!(credits(&a, &roots), credits(&b, &roots));
        b.contributors = None;
        assert!(credits(&b, &roots).is_none());
    }
}
