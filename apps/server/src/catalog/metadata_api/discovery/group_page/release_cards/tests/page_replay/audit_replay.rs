use super::*;
use std::sync::Arc;

#[tokio::test]
async fn complete_conflicting_tracklists_revoke_only_automatic_edges_and_persist_veto() {
    use crate::catalog::metadata_api::release_decisions as saved;
    let (_folder, db, root) = fixture_database().await;
    let mono = crate::metadata::monochrome::Monochrome::for_json_fixture(
        db.clone(),
        Arc::new(|path| {
            assert_eq!(path, "/releases/282168064454320128");
            let mut album = monochrome();
            let mut second = album["tracks"][0].clone();
            second["trackId"] = "282168326804062209".into();
            second["trackNumber"] = 2.into();
            second["title"] = "Another Song".into();
            album["tracks"].as_array_mut().unwrap().push(second);
            album["trackCount"] = 2.into();
            Ok(album)
        }),
    );
    let net = crate::metadata::netease::Netease::for_json_fixture(
        db.clone(),
        Arc::new(|path| {
            assert_eq!(path, "api/v1/album/362597648");
            let album = netease();
            Ok(
                json!({"code":200,"album":album,"songs":[{"id":362597649_i64,"name":"Other song","dt":243317,"ar":[{"id":37231059,"name":"Ado"}],"al":album}]}),
            )
        }),
    );
    let catalog = fixture_catalog(db.clone(), mono, net);
    let mono_album = DiscoveryAlbum {
        import_track_count: None,
        id: MONO_ID.into(),
        title: "Stars of Lyra+".into(),
        artist: Some(artist(MONO_ARTIST)),
        artwork: None,
        release_date: Some("2026-02-17".into()),
        release_type: Some("single".into()),
    };
    let ne_album = DiscoveryAlbum {
        import_track_count: None,
        id: NETEASE_ID.into(),
        title: "星布谷地-居谷地，见繁星".into(),
        artist: Some(artist(NETEASE_ARTIST)),
        artwork: None,
        release_date: Some("2026-02-18".into()),
        release_type: Some("single".into()),
    };
    let cards = [
        (mono_album, MONO_ARTIST.to_owned()),
        (ne_album, NETEASE_ARTIST.to_owned()),
    ];
    let sources = [
        (false, 0, SourceId::Monochrome, &cards[0].1),
        (false, 1, SourceId::Netease, &cards[1].1),
    ];
    let keys = BTreeMap::from([(MONO_ID, MONO_ARTIST), (NETEASE_ID, NETEASE_ARTIST)]);
    let pair = vec![(MONO_ID.to_owned(), NETEASE_ID.to_owned())];
    saved::save_verified(&catalog, &root, pair.clone(), &keys)
        .await
        .unwrap();
    let rows = saved::decisions(&mut db.acquire().await.unwrap(), &root)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        super::super::super::audit::contradicted(&catalog, &cards, &sources, &rows)
            .await
            .is_empty(),
        "disabled AI never undoes saved identities"
    );
    sqlx::query("UPDATE ai_settings SET enabled=1,model='fixture' WHERE id=1")
        .execute(&db)
        .await
        .unwrap();
    let contradicted =
        super::super::super::audit::contradicted(&catalog, &cards, &sources, &rows).await;
    assert_eq!(contradicted, pair);
    assert!(
        saved::reject_auto_track_count(&catalog, &root, contradicted.clone())
            .await
            .unwrap()
    );
    saved::save_verified(&catalog, &root, pair.clone(), &keys)
        .await
        .unwrap();
    let rows = saved::decisions(&mut db.acquire().await.unwrap(), &root)
        .await
        .unwrap();
    assert!(
        rows.is_empty(),
        "disproved edge cannot reappear automatically"
    );
    sqlx::query(
        "INSERT INTO artist_release_decisions VALUES(?,?,?,?,?,'admin',1,1,?,'manual title',1)",
    )
    .bind(&root)
    .bind(MONO_ID)
    .bind(NETEASE_ID)
    .bind(MONO_ARTIST)
    .bind(NETEASE_ARTIST)
    .bind(MONO_ID)
    .execute(&db)
    .await
    .unwrap();
    assert!(
        !saved::reject_auto_track_count(&catalog, &root, contradicted)
            .await
            .unwrap()
    );
    let rows = saved::decisions(&mut db.acquire().await.unwrap(), &root)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].revision, 1);
}
