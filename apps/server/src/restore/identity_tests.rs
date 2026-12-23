use super::*;

#[tokio::test]
async fn restoring_a_pre_identity_snapshot_retains_the_current_server_id() {
    let dir = tempfile::tempdir().unwrap();
    let live_path = dir.path().join("live.sqlite");
    let current = crate::open_database(&live_path).await.unwrap();
    let id = crate::auth::server_info::identity(&current).await.unwrap();
    current.close().await;
    let snapshot = dir.path().join("old.sqlite");
    let mut previous = SqliteConnection::connect_with(&crate::sqlite_options(&snapshot))
        .await
        .unwrap();
    sqlx::migrate!().run_to(155, &mut previous).await.unwrap();
    previous.close().await.unwrap();
    let restored = swap_database(&live_path, &snapshot, Some(id))
        .await
        .unwrap();
    assert_eq!(
        crate::auth::server_info::identity(&restored).await.unwrap(),
        id
    );
    restored.close().await;
}
