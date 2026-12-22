use super::*;

fn search_hits(same: bool) -> DiscoveryResult {
    let card = |id: &str, key: &str, title: &str, date: &str, cover: &str| DiscoveryAlbum {
        import_track_count: None,
        id: id.into(),
        title: title.into(),
        artist: Some(artist(key)),
        artwork: Some(cover.into()),
        release_date: Some(date.into()),
        release_type: Some(if same { "album" } else { "single" }.into()),
    };
    DiscoveryResult {
        albums: vec![
            card(MONO_ID, MONO_ARTIST, "Vivarium", "2026-02-17", MONO_COVER),
            card(
                NETEASE_ID,
                NETEASE_ARTIST,
                if same { "Vivarium" } else { "ビバリウム" },
                "2026-02-18",
                NETEASE_COVER,
            ),
        ],
        ..Default::default()
    }
}

#[tokio::test]
async fn global_search_replays_saved_title_without_network_but_checks_owner_policy_versions_and_veto(
) {
    use crate::catalog::metadata_api::discovery::search_albums::deduplicate;
    let (_folder, catalog, root, provider) = fixture().await;
    sqlx::query(
        "INSERT INTO artist_release_decisions VALUES(?,?,?,?,?,'admin',1,1,?,'ビバリウム',1)",
    )
    .bind(&root)
    .bind(MONO_ID)
    .bind(NETEASE_ID)
    .bind(MONO_ARTIST)
    .bind(NETEASE_ARTIST)
    .bind(NETEASE_ID)
    .execute(&catalog.database)
    .await
    .unwrap();
    provider.abort();
    let _ = provider.await;
    let mut current = search_hits(false);
    let mut namesake = current.albums[1].clone();
    namesake.id = "ne-a-123456".into();
    namesake.artist = Some(artist("ne-b-345678"));
    current.albums.push(namesake);
    deduplicate(&catalog, &mut current).await;
    assert_eq!(current.albums.len(), 2);
    assert_eq!(current.albums[0].title, "ビバリウム");
    assert_eq!(current.albums[0].id, MONO_ID);
    assert_eq!(current.albums[0].artwork.as_deref(), Some(MONO_COVER));
    assert_eq!(current.release_card_aliases[NETEASE_ID], MONO_ID);
    assert!(!current.release_card_aliases.contains_key("ne-a-123456"));

    let mut changed = search_hits(false);
    changed.albums[1].title = "ビバリウム (Live)".into();
    deduplicate(&catalog, &mut changed).await;
    assert_eq!(changed.albums.len(), 2);
    assert!(changed.release_card_aliases.is_empty());
    sqlx::query("UPDATE central_source_policy SET overrides=?")
        .bind(r#"[{"operation":"metadata","source":"netease","enabled":false,"priority":1}]"#)
        .execute(&catalog.database)
        .await
        .unwrap();
    let mut disabled = search_hits(false);
    deduplicate(&catalog, &mut disabled).await;
    assert_eq!(disabled.albums.len(), 2);
    sqlx::query("UPDATE central_source_policy SET overrides='[]'")
        .execute(&catalog.database)
        .await
        .unwrap();
    sqlx::query("UPDATE artist_release_decisions SET active=0,revision=2")
        .execute(&catalog.database)
        .await
        .unwrap();
    let mut recalled = search_hits(true);
    deduplicate(&catalog, &mut recalled).await;
    assert_eq!(recalled.albums.len(), 2);
    assert!(recalled.release_card_aliases.is_empty());

    sqlx::query("UPDATE artist_release_decisions SET active=1,revision=3")
        .execute(&catalog.database)
        .await
        .unwrap();
    let mut tx = catalog.database.begin().await.unwrap();
    let member: String = sqlx::query_scalar(
        "SELECT artist_id FROM discovery_artist_identities WHERE discovery_id=?",
    )
    .bind(NETEASE_ARTIST)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(
        crate::catalog::artist_identity_groups::revoke(&mut tx, &member, 3)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    let mut separated = search_hits(false);
    deduplicate(&catalog, &mut separated).await;
    assert_eq!(separated.albums.len(), 2);
    assert!(separated.release_card_aliases.is_empty());
}

#[tokio::test]
async fn global_search_persists_live_strict_primary_proof_only_after_artist_group_is_known() {
    use crate::catalog::metadata_api::discovery::search_albums::deduplicate;
    let (_folder, catalog, root, provider) = fixture_with_tracks(true).await;
    let member: String = sqlx::query_scalar(
        "SELECT artist_id FROM discovery_artist_identities WHERE discovery_id=?",
    )
    .bind(NETEASE_ARTIST)
    .fetch_one(&catalog.database)
    .await
    .unwrap();
    sqlx::query("DELETE FROM artist_identity_members WHERE member_id=?")
        .bind(member)
        .execute(&catalog.database)
        .await
        .unwrap();
    // Unowned/unknown result must not create a durable equivalence.
    sqlx::query("DELETE FROM discovery_artist_identities WHERE discovery_id=?")
        .bind(NETEASE_ARTIST)
        .execute(&catalog.database)
        .await
        .unwrap();
    let mut unknown = search_hits(true);
    deduplicate(&catalog, &mut unknown).await;
    assert_eq!(unknown.albums.len(), 1);
    let count = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM artist_release_decisions")
            .fetch_one(&catalog.database)
    };
    assert_eq!(count().await.unwrap(), 0);

    let mut tx = catalog.database.begin().await.unwrap();
    crate::catalog::artist_identity_groups::manual::confirm(
        &mut tx,
        &root,
        &[MONO_ARTIST.into()],
        artist(NETEASE_ARTIST),
        9,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let mut verified = search_hits(true);
    deduplicate(&catalog, &mut verified).await;
    assert_eq!(verified.albums.len(), 1);
    assert_eq!(count().await.unwrap(), 1);
    provider.abort();
    let _ = provider.await;
    let mut offline = search_hits(true);
    deduplicate(&catalog, &mut offline).await;
    assert_eq!(offline.release_card_aliases[NETEASE_ID], MONO_ID);
    assert_eq!(count().await.unwrap(), 1);
}
