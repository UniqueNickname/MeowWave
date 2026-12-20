use super::*;

#[tokio::test]
async fn repeated_release_import_preserves_shared_recording_and_disc_positions() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("release.sqlite"))
        .await
        .unwrap();
    let artist = json!([{"name":"Artist","artist":{"id":Uuid::new_v4(),"name":"Artist"}}]);
    let rec = json!({"id":Uuid::new_v4(),"title":"Track","length":123000,"artist-credit":artist});
    let mut release: Release = serde_json::from_value(json!({
        "id":Uuid::new_v4(),"title":"Album","date":"2024-05","artist-credit":artist,
        "release-group":{"id":Uuid::new_v4(),"title":"Album","primary-type":"Album"},
        "media":[{"position":1,"track-count":1,"tracks":[{"id":Uuid::new_v4(),"position":1,"number":"1","title":"Track","recording":rec}]},
                 {"position":2,"track-count":1,"tracks":[{"id":Uuid::new_v4(),"position":1,"number":"1","title":"Track","recording":rec}]}]
    })).unwrap();
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let first = import(&mut tx, &release).await.unwrap();
    assert_eq!(import(&mut tx, &release).await.unwrap(), first);
    release.id = Uuid::new_v4();
    let second = import(&mut tx, &release).await.unwrap();
    assert_ne!(first, second);
    let count: (i64,i64,i64,i64) = sqlx::query_as("SELECT (SELECT count(*) FROM recordings),
        (SELECT count(*) FROM release_tracks), (SELECT count(*) FROM artists), (SELECT count(*) FROM release_groups)")
        .fetch_one(&mut *tx).await.unwrap();
    assert_eq!(count, (1, 4, 1, 1));
    assert_eq!(date(Some("2024-05")), (Some("2024-05-01".into()), "month"));
    assert_eq!(date(Some("2024-02-31")), (None, "unknown"));
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn refresh_retains_ids_fills_only_gaps_and_never_overwrites_a_locked_field() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("catalog.sqlite");
    let db = crate::open_database(&path).await.unwrap();
    crate::auth::bootstrap_admin(&db, "Owner", "synthetic password only")
        .await
        .unwrap();
    let artists = json!([{"name":"Artist","artist":{"id":Uuid::new_v4(),"name":"Artist"}}]);
    let track = Uuid::new_v4();
    let mut release: Release = serde_json::from_value(json!({
        "id":Uuid::new_v4(),"title":"Known release","artist-credit":artists,
        "release-group":{"id":Uuid::new_v4(),"title":"Known group","primary-type":"Album"},
        "media":[{"position":1,"tracks":[{"id":Uuid::new_v4(),"position":1,"number":"A1","title":"Title","recording":{"id":track,"title":"Title","artist-credit":artists}}]}]
    })).unwrap();
    let mut tx = db.begin().await.unwrap();
    let id = import(&mut tx, &release).await.unwrap();
    let id_string = id.to_string();
    let track_id: String =
        sqlx::query_scalar("SELECT recording_id FROM release_tracks WHERE release_id=?")
            .bind(&id_string)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    let exact = &mut release.media[0].tracks[0].recording;
    exact.length = Some(123_000);
    exact.title = "Provider correction".into();
    sqlx::query("INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at,locked_by)
        SELECT 'manual','recording',?,'title','\"Title\"','manual',1,1,id FROM users LIMIT 1")
        .bind(&track_id).execute(&mut *tx).await.unwrap();
    assert!(
        !gaps::recording(&mut tx, &track_id, exact, now_ms().unwrap())
            .await
            .unwrap()
    );
    sqlx::query("DELETE FROM metadata_evidence WHERE id='manual'")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        gaps::recording(&mut tx, &track_id, exact, now_ms().unwrap())
            .await
            .unwrap()
    );
    exact.length = Some(323_000);
    assert!(
        !gaps::recording(&mut tx, &track_id, exact, now_ms().unwrap())
            .await
            .unwrap()
    );
    release.date = Some("2025-02".into());
    assert_eq!(import(&mut tx, &release).await.unwrap(), id);
    release.date = Some("2026-03-01".into());
    assert_eq!(import(&mut tx, &release).await.unwrap(), id);
    tx.commit().await.unwrap();
    db.close().await;
    let reopened = crate::open_database(&path).await.unwrap();
    let item: (String,String,Option<i64>,String,String,i64) = sqlx::query_as(
        "SELECT rt.recording_id,r.title,r.duration_ms,rel.release_date,rel.date_precision,rel.revision
         FROM releases rel JOIN release_tracks rt ON rt.release_id=rel.id JOIN recordings r ON r.id=rt.recording_id
         WHERE rel.id=?",
    ).bind(id_string).fetch_one(&reopened).await.unwrap();
    assert_eq!(
        item,
        (
            track_id,
            "Title".into(),
            Some(123000),
            "2025-02-01".into(),
            "month".into(),
            2
        )
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM audio_assets")
            .fetch_one(&reopened)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn reused_mbid_cannot_attach_a_conflicting_version_or_same_name_artist() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("catalog.sqlite"))
        .await
        .unwrap();
    let artist = Uuid::new_v4();
    let track = Uuid::new_v4();
    let candidate = |artist: Uuid, title: &str, length: u64| -> Recording {
        serde_json::from_value(json!({
            "id":track,"title":title,"length":length,
            "artist-credit":[{"name":"Becko","artist":{"id":artist,"name":"Becko"}}]
        }))
        .unwrap()
    };
    let mut tx = db.begin().await.unwrap();
    let original = recording(&mut tx, &candidate(artist, "Song", 180_000), &[], 1)
        .await
        .unwrap();
    for different in [
        candidate(Uuid::new_v4(), "Song", 180_000),
        candidate(artist, "Song (Off Vocal)", 180_000),
        candidate(artist, "Song", 220_000),
    ] {
        assert!(matches!(
            recording(&mut tx, &different, &[], 2).await,
            Err(AuthFailure::Validation)
        ));
    }
    assert_eq!(
        recording(&mut tx, &candidate(artist, "Song", 180_050), &[], 3)
            .await
            .unwrap(),
        original
    );
    let counts: (i64, i64) =
        sqlx::query_as("SELECT (SELECT count(*) FROM recordings),(SELECT count(*) FROM artists)")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(counts, (1, 1));
    tx.commit().await.unwrap();
}
