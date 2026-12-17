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
