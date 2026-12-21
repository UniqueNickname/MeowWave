use super::*;
use serde_json::json;

#[test]
fn persistent_edges_choose_transitive_deterministic_groups_without_title_matching() {
    let map = groups_for(
        ["4".into(), "7".into(), "ne-a-1".into()],
        vec![
            ("mc-a-1".into(), "ne-a-1".into()),
            ("4".into(), "mc-a-1".into()),
        ],
    );
    for id in ["4", "mc-a-1", "ne-a-1"] {
        assert_eq!(map[id], "4");
    }
    assert_eq!(map["7"], "7");
}

#[tokio::test]
async fn reversible_preferences_survive_restart_without_provider_and_isolate_accounts() {
    let base = tempfile::tempdir().unwrap();
    let path = base.path().join("visibility.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    let artist = {
        let mut tx = db.begin().await.unwrap();
        let artist: crate::metadata::deezer::DiscoveryArtist =
            serde_json::from_value(json!({"id":"21","name":"Fixture"})).unwrap();
        let id = crate::catalog::artist_identity::import(&mut tx, artist)
            .await
            .unwrap()
            .id;
        tx.commit().await.unwrap();
        id
    };
    for user in ["viewer-1", "viewer-2"] {
        sqlx::query("INSERT INTO users VALUES(?1,?1,?1,'fake','user','active',1,1,1)")
            .bind(user)
            .execute(&db)
            .await
            .unwrap();
    }
    let snapshot = json!({
        "artists": [],"tracks": [],"next_offset": null,"partial": false,
        "albums": [
            {"id":"89","title":"Demo (Live)","artist":{"id":"21","name":"Fixture"},"release_date":"2025-08-08","release_type":"album"},
            {"id":"90","title":"Demo (Live)","artist":{"id":"22","name":"Unrelated"},"release_type":"album"},
            {"id":"91","title":"Demo","artist":{"id":"21","name":"Fixture"},"release_type":"album"}
        ]
    });
    sqlx::query("INSERT INTO artist_identity_page_snapshots VALUES ('21',?,1)")
        .bind(snapshot.to_string())
        .execute(&db)
        .await
        .unwrap();

    {
        let mut tx = db.begin().await.unwrap();
        assert!(matches!(
            visibility(&mut tx, "viewer-1", &artist, Some(("90", true))).await,
            Err(AuthFailure::ReleaseNotFound)
        ));
        let first = visibility(&mut tx, "viewer-1", &artist, Some(("89", true)))
            .await
            .unwrap();
        assert_eq!(first.hidden_releases.len(), 1);
        assert_eq!(first.hidden_releases[0].title, "Demo (Live)");
        let repeated = visibility(&mut tx, "viewer-1", &artist, Some(("89", true)))
            .await
            .unwrap();
        assert_eq!(repeated.hidden_releases.len(), 1);
        assert!(visibility(&mut tx, "viewer-2", &artist, None)
            .await
            .unwrap()
            .hidden_releases
            .is_empty());
        assert_eq!(
            private(first).headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        tx.commit().await.unwrap();
    }
    sqlx::query("DELETE FROM artist_identity_page_snapshots")
        .execute(&db)
        .await
        .unwrap();
    db.close().await;
    let db = crate::open_database(&path).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    let previous = visibility(&mut tx, "viewer-1", &artist, None)
        .await
        .unwrap();
    assert!(previous.release_visibility_ids.is_empty());
    assert_eq!(previous.hidden_releases[0].release_id, "89");
    let restored = visibility(&mut tx, "viewer-1", &artist, Some(("89", false)))
        .await
        .unwrap();
    assert!(restored.hidden_releases.is_empty());
    assert!(
        visibility(&mut tx, "viewer-1", &artist, Some(("89", false)))
            .await
            .unwrap()
            .hidden_releases
            .is_empty()
    );
    tx.commit().await.unwrap();
}
