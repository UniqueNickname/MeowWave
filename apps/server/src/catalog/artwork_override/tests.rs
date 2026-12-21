use super::*;

#[tokio::test]
async fn rejects_cross_entity_assets_and_preserves_lock_on_stale_write() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("artwork.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let id = Uuid::from_u128(1);
    let other = Uuid::from_u128(2);
    for artist in [id, other] {
        sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,'Same name','same name',1)")
            .bind(artist.to_string()).execute(&mut *tx).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO artwork_assets
        (id,artist_id,provenance,sha256,size_bytes,mime_type,width,height,variant,revision)
        VALUES ('a',?,'fixture',?,123,'image/png',10,10,'original',1)",
    )
    .bind(other.to_string())
    .bind("a".repeat(64))
    .execute(&mut *tx)
    .await
    .unwrap();
    let target = Target {
        kind: Kind::Artist,
        id,
    };
    let selected = Selection {
        choice: Choice::Upload,
        external_id: None,
        remote_url: None,
        asset_id: Some("a".into()),
    };
    assert!(matches!(
        replace(&mut tx, target, 0, true, Some(&selected)).await,
        Err(AuthFailure::Validation)
    ));
    assert_eq!(replace(&mut tx, target, 0, true, None).await.unwrap(), 1);
    assert!(matches!(
        replace(&mut tx, target, 0, false, None).await,
        Err(AuthFailure::SyncConflict)
    ));
    assert!(load(&mut tx, target).await.unwrap().locked);
    assert_eq!(replace(&mut tx, target, 1, false, None).await.unwrap(), 2);
    assert!(!load(&mut tx, target).await.unwrap().locked);
    assert_eq!(
        load(
            &mut tx,
            Target {
                kind: Kind::Artist,
                id: other
            }
        )
        .await
        .unwrap(),
        Current::default()
    );
}

#[tokio::test]
async fn artist_options_include_only_confirmed_allowed_profiles_and_can_be_selected() {
    use meowwave_native_music::provider_registry::central::SourceSurface;
    use serde_json::json;

    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("linked-artwork.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let id = Uuid::from_u128(1);
    let fixtures = [
        (
            "10",
            Some(
                "https://cdn-images.dzcdn.net/images/artist/exact-artist/500x500-000000-80-0-0.jpg",
            ),
        ),
        ("mc-b-11", None),
        ("ne-b-12", Some("https://p2.music.126.net/cover/123.jpg")),
        (
            "bc-b-13",
            Some("https://f4.bcbits.com/img/0012345678_9.jpg"),
        ),
        (
            "mc-b-14",
            Some("https://apiv2.monochrome.st/default/proxy/c/media/14-5A04.jpg"),
        ),
    ];
    for (i, (profile, artwork)) in fixtures.into_iter().enumerate() {
        let artist = Uuid::from_u128(i as u128 + 1).to_string();
        sqlx::query(
            "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,'Fixture','fixture',1)",
        )
        .bind(&artist)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO discovery_artist_identities VALUES (?,?,?)")
            .bind(profile)
            .bind(&artist)
            .bind(artwork)
            .execute(&mut *tx)
            .await
            .unwrap();
        if (1..=3).contains(&i) {
            sqlx::query("INSERT INTO artist_identity_members VALUES (?,?,1,'{}',1)")
                .bind(artist)
                .bind(id.to_string())
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    sqlx::query("INSERT INTO artist_identity_page_snapshots VALUES ('mc-b-11',?,1)")
        .bind(json!({"artists":[
            {"id":"mc-b-14","artwork":"https://apiv2.monochrome.st/default/proxy/c/media/14-5A04.jpg"},
            {"id":"mc-b-11","artwork":"https://apiv2.monochrome.st/default/proxy/c/media/11-5A04.jpg"}
        ]}).to_string()).execute(&mut *tx).await.unwrap();
    let target = Target {
        kind: Kind::Artist,
        id,
    };
    let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Server)
        .await
        .unwrap();
    let options = available(&mut tx, target, &policy).await.unwrap();
    assert_eq!(options.len(), 4);
    let (_, mono) = options
        .iter()
        .find(|(option, _)| option.choice == Choice::MonochromeArtist)
        .unwrap();
    assert_eq!(mono.external_id.as_deref(), Some("mc-b-11"));
    assert!(mono
        .remote_url
        .as_deref()
        .unwrap()
        .ends_with("/11-5A04.jpg"));
    replace(&mut tx, target, 0, true, Some(mono)).await.unwrap();
    assert_eq!(
        load(&mut tx, target).await.unwrap().selection.as_ref(),
        Some(mono)
    );
    sqlx::query("UPDATE central_source_policy SET overrides=? WHERE id=1")
        .bind(
            json!([{"operation":"artwork","source":"monochrome","enabled":false,"priority":0}])
                .to_string(),
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Server)
        .await
        .unwrap();
    let choices = available(&mut tx, target, &policy).await.unwrap();
    assert_eq!(choices.len(), 3);
    assert!(choices
        .iter()
        .all(|(option, _)| option.choice != Choice::MonochromeArtist));
}
