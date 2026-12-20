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
