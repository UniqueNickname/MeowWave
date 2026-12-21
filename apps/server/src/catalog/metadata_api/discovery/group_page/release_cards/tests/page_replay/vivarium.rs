use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

use super::*;

const ONLINE: u8 = 0;
const EVIDENCE_UNAVAILABLE: u8 = 1;
const OFFLINE: u8 = 2;

async fn scripted_fixture() -> (tempfile::TempDir, Catalog, String, Arc<AtomicU8>) {
    let (folder, database, root) = fixture_database().await;
    let stage = Arc::new(AtomicU8::new(ONLINE));
    let monochrome = crate::metadata::monochrome::Monochrome::for_json_fixture(
        database.clone(),
        Arc::new({
            let stage = stage.clone();
            move |path| {
                if stage.load(Ordering::Relaxed) == OFFLINE {
                    return Err(MetadataError::Unavailable);
                }
                match path {
                    "/artists/153555933190950912" => Ok(json!({
                        "artistId":"153555933190950912", "name":"Ado", "albums":[monochrome()]
                    })),
                    "/releases/282168064454320128" => Ok(monochrome()),
                    _ => panic!("unexpected Monochrome fixture route: {path}"),
                }
            }
        }),
    );
    let netease = crate::metadata::netease::Netease::for_json_fixture(
        database.clone(),
        Arc::new({
            let stage = stage.clone();
            move |path| {
                let stage = stage.load(Ordering::Relaxed);
                let album_evidence = "api/v1/album/362597648";
                if stage == OFFLINE || (stage == EVIDENCE_UNAVAILABLE && path == album_evidence) {
                    return Err(MetadataError::Unavailable);
                }
                match path {
                    "api/artist/37231059" => Ok(json!({
                        "code":200, "artist":{"id":37231059,"name":"Ado"}, "hotSongs":[]
                    })),
                    "api/search/get" => Ok(json!({"code":200,"result":{"albums":[netease()]}})),
                    "api/v1/album/362597648" => {
                        let album = netease();
                        Ok(json!({"code":200,"album":album,"songs":[{
                            "id":362597649_i64,"name":album["name"],"dt":243317,
                            "ar":[{"id":37231059,"name":"Ado"}],"al":album
                        }]}))
                    }
                    _ => panic!("unexpected NetEase fixture route: {path}"),
                }
            }
        }),
    );
    (
        folder,
        fixture_catalog(database, monochrome, netease),
        root,
        stage,
    )
}

async fn fetch(catalog: &Catalog, id: &str) -> DiscoveryResult {
    super::super::super::super::page(catalog, id)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn manual_artist_group_replays_the_vivarium_date_offset_but_not_conflicting_cover() {
    let (_folder, catalog, root, stage) = scripted_fixture().await;
    seed_test_cover(MONO_COVER, &cover(false));
    seed_test_cover(NETEASE_COVER, &cover(true));
    let first = fetch(&catalog, NETEASE_ARTIST).await;
    assert!(!first.partial);
    assert_eq!(first.albums.len(), 2, "different covers must not merge");
    assert!(first.release_card_aliases.is_empty());

    // A missing exact provider proof must not merge even with matching
    // covers. Drive this failure directly rather than racing an HTTP deadline.
    seed_test_cover(NETEASE_COVER, &cover(false));
    stage.store(EVIDENCE_UNAVAILABLE, Ordering::Relaxed);
    let unavailable = fetch(&catalog, NETEASE_ARTIST).await;
    assert!(!unavailable.partial);
    assert_eq!(
        unavailable.albums.len(),
        2,
        "cover equality is not release evidence"
    );
    assert!(unavailable.release_card_aliases.is_empty());

    stage.store(ONLINE, Ordering::Relaxed);
    let matched = fetch(&catalog, NETEASE_ARTIST).await;
    assert!(!matched.partial);
    assert_eq!(
        matched.albums.len(),
        1,
        "same recording and cover should reconcile"
    );
    assert_eq!(matched.albums[0].title, "Vivarium");
    assert_eq!(matched.albums[0].id, MONO_ID);
    assert_eq!(matched.albums[0].artwork.as_deref(), Some(MONO_COVER));
    assert_eq!(
        matched
            .release_card_aliases
            .get(NETEASE_ID)
            .map(String::as_str),
        Some(MONO_ID)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM artist_release_decisions WHERE provenance='verified'"
        )
        .fetch_one(&catalog.database)
        .await
        .unwrap(),
        1,
        "positive verification must persist exactly one proof",
    );

    stage.store(OFFLINE, Ordering::Relaxed);
    let reopened = fetch(&catalog, &root).await;
    assert!(reopened.partial);
    assert_eq!(reopened.albums.len(), 1);
    assert_eq!(reopened.release_card_aliases[NETEASE_ID], MONO_ID);
}
