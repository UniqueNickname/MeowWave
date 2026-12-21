use super::*;

fn artist(id: &str, name: &str) -> DiscoveryArtist {
    DiscoveryArtist {
        id: id.into(),
        name: name.into(),
        artwork: None,
        release_count: None,
    }
}

#[tokio::test]
async fn original_rows_remain_reversible_and_subscriptions_are_owner_scoped() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("groups.sqlite"))
        .await
        .unwrap();
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
    for id in ["alice", "bob"] {
        sqlx::query(
            "INSERT INTO users VALUES(?1,?1,?1,'fake fixture password hash','user','active',1,1,1)",
        )
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    let deezer = artist("11", "Ken Ashcorp");
    let mono = artist("mc-b-22", "KEN ASHCORP");
    let netease = artist("ne-b-33", "Ken Ashcorp");
    let first = artist_identity::import(&mut tx, deezer.clone())
        .await
        .unwrap();
    let second = artist_identity::import(&mut tx, mono.clone())
        .await
        .unwrap();
    sqlx::query("UPDATE artists SET created_at=1 WHERE id=?")
        .bind(&first.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO followed_artists VALUES('alice',?,1,4,200)")
        .bind(&second.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO followed_artists VALUES('bob',?,0,2,250)")
        .bind(&first.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    confirm(
        &mut tx,
        deezer.clone(),
        mono.clone(),
        Evidence::MultipleReleases,
        &[],
    )
    .await
    .unwrap();
    confirm(
        &mut tx,
        deezer.clone(),
        mono.clone(),
        Evidence::MultipleReleases,
        &[],
    )
    .await
    .unwrap();
    let links = resolve_keys(&mut tx, &["11", "mc-b-22"]).await.unwrap();
    assert_eq!(links["11"], first.id);
    assert_eq!(links["mc-b-22"], first.id);
    assert_eq!(
        artist_identity::get(&mut tx, &second.id).await.unwrap().id,
        first.id
    );
    let rows: Vec<(String, String, bool, i64)> = sqlx::query_as(
        "SELECT user_id,entity_id,active,version FROM canonical_followed_artists ORDER BY user_id",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        rows,
        [
            ("alice".into(), first.id.clone(), true, 4),
            ("bob".into(), first.id.clone(), false, 2)
        ]
    );
    let members = keys_for(&mut tx, &first.id).await.unwrap();
    extend_group(
        &mut tx,
        &first.id,
        &members,
        netease.clone(),
        &[
            (&members[0], Evidence::MultipleReleases, &[]),
            (&members[1], Evidence::StandardIdentifiers, &[]),
        ],
    )
    .await
    .unwrap();
    assert_eq!(
        resolve_keys(&mut tx, &["ne-b-33"]).await.unwrap()["ne-b-33"],
        first.id
    );
    let original: String =
        sqlx::query_scalar("SELECT entity_id FROM followed_artists WHERE user_id='alice'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(original, second.id);
    let loser: String = sqlx::query_scalar(
        "SELECT artist_id FROM discovery_artist_identities WHERE discovery_id='ne-b-33'",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert!(revoke(&mut tx, &loser, 500).await.unwrap());
    extend_group(
        &mut tx,
        &first.id,
        &members,
        netease,
        &[
            (&members[0], Evidence::MultipleReleases, &[]),
            (&members[1], Evidence::MultipleReleases, &[]),
        ],
    )
    .await
    .unwrap();
    assert_eq!(
        resolve_keys(&mut tx, &["ne-b-33"]).await.unwrap()["ne-b-33"],
        loser
    );
    assert!(revoke(&mut tx, &second.id, 600).await.unwrap());
    confirm(&mut tx, deezer, mono, Evidence::MultipleReleases, &[])
        .await
        .unwrap();
    assert_eq!(
        resolve_keys(&mut tx, &["mc-b-22"]).await.unwrap()["mc-b-22"],
        second.id
    );
    let audit_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM artist_identity_audit")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(audit_count, 4);
    tx.commit().await.unwrap();
}
