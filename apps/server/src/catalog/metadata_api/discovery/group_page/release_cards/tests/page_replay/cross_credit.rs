use super::*;

const CROSS_MONO_COVER: &str =
    "https://apiv2.monochrome.st/default/proxy/mi/282168064454320128-1A03.jpg";
const CROSS_NE_COVER: &str =
    "https://p2.music.126.net/L4ofD2OdVjxxh0jhbLysVw==/109951172762879057.jpg";

fn primary_release() -> Value {
    let mut album = monochrome();
    album["title"] = "Synthetic Game Soundtrack".into();
    album["releaseType"] = "ALBUM".into();
    album["trackCount"] = 8.into();
    album["upc"] = Value::Null;
    album["artwork"] = CROSS_MONO_COVER.into();
    album["tracks"] = (0..8).map(|i| json!({
        "trackId":(282168326804062208_u64+i).to_string(),"title":format!("Fixture Movement {i}"),
        "releaseId":"282168064454320128","artists": album["artists"],
        "duration":120000+i*2000,"discNumber":1,"trackNumber":i+1
    })).collect::<Vec<_>>().into();
    album
}

fn guest_release() -> Value {
    let mut album = netease();
    album["name"] = "架空ゲーム音楽集".into();
    album["artist"] = json!({"id":99,"name":"Other Artist"});
    album["artists"] = json!([album["artist"]]);
    album["type"] = Value::Null;
    album["picUrl"] = CROSS_NE_COVER.into();
    album["size"] = 8.into();
    // Same exact release date as the primary source in local catalog time.
    album["publishTime"] = 1771257600000_i64.into();
    album
}

async fn run(conflict: bool) {
    let (_folder, database, root) = fixture_database().await;
    let mono = crate::metadata::monochrome::Monochrome::for_json_fixture(
        database.clone(),
        std::sync::Arc::new(|path| match path {
            "/artists/153555933190950912" => Ok(
                json!({"artistId":"153555933190950912","name":"Ado","albums":[primary_release()]}),
            ),
            "/releases/282168064454320128" => Ok(primary_release()),
            _ => Err(MetadataError::Unavailable),
        }),
    );
    let ne = crate::metadata::netease::Netease::for_json_fixture(
        database.clone(),
        std::sync::Arc::new(move |path| {
            let album = guest_release();
            let row = |i: u64| {
                json!({"id":362597649_u64+i,"name":format!("Fixture Movement {i}"),"dt":120000+i*2000,
                "ar":[{"id":98,"name":"Lead Performer"},{"id":37231059,"name":"Ado"}],"al":album})
            };
            match path {
                "api/artist/37231059" => Ok(
                    json!({"code":200,"artist":{"id":37231059,"name":"Ado"},"hotSongs":[row(0)]}),
                ),
                "api/search/get" => Ok(json!({"code":200,"result":{"albums":[],"albumCount":0}})),
                "api/v1/album/362597648" => {
                    let mut songs: Vec<_> = (0..8).map(row).collect();
                    if conflict {
                        songs[4]["dt"] = 400000.into();
                    }
                    Ok(json!({"code":200,"album":album,"songs":songs}))
                }
                _ => Err(MetadataError::Unavailable),
            }
        }),
    );
    seed_test_cover(CROSS_MONO_COVER, &cover(false));
    seed_test_cover(CROSS_NE_COVER, &cover(false));
    // Guest-only credits are allowed for edition comparison, never as proof
    // of primary artist identity (the exact album owner is not a track artist).
    assert!(ne
        .artist_release_evidence(NETEASE_ID, &artist(NETEASE_ARTIST), None, true, false, 150)
        .await
        .unwrap()
        .is_none());
    let catalog = fixture_catalog(database, mono, ne);
    let page = super::super::super::super::page_for_import(&catalog, &root, None)
        .await
        .unwrap()
        .unwrap();
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM artist_release_decisions WHERE artist_id=? AND active=1",
    )
    .bind(&root)
    .fetch_one(&catalog.database)
    .await
    .unwrap();
    if conflict {
        assert_eq!(page.albums.len(), 2);
        assert_eq!(rows, 0);
    } else {
        assert_eq!(page.albums.len(), 1);
        assert_eq!(rows, 1);
        assert_eq!(page.release_card_aliases.len(), 1);
        assert!(page.manual_release_merge_ids.contains_key(MONO_ID));
        let replay = super::super::super::super::page(&catalog, &root)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replay.albums.len(), 1);
        assert_eq!(replay.release_card_aliases, page.release_card_aliases);
        sqlx::query("UPDATE artist_release_decisions SET provenance='admin',active=0,revision=1,retained_title_release_id=first_release_id,retained_title='Synthetic Game Soundtrack' WHERE artist_id=?")
            .bind(&root)
            .execute(&catalog.database)
            .await
            .unwrap();
        let revoked = super::super::super::super::page_for_import(&catalog, &root, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(revoked.albums.len(), 2);
        assert!(revoked.release_card_aliases.is_empty());
    }
}

#[tokio::test]
async fn exhaustive_primary_and_guest_soundtrack_are_persisted_as_one_edition() {
    run(false).await;
}

#[tokio::test]
async fn identical_cover_does_not_merge_conflicting_guest_tracklist() {
    run(true).await;
}
