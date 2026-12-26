use super::*;

#[tokio::test]
async fn stale_errors_are_retired_only_for_the_exact_device_and_recording() {
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("sync.sqlite"))
        .await
        .unwrap();
    let recording = Uuid::new_v4().to_string();
    let device = Uuid::new_v4();
    let other = Uuid::new_v4();
    for current in [device, other] {
        sqlx::query("INSERT INTO auto_download_intents(device_id,recording_id,download_error) VALUES(?,?,'OLD_ERROR')")
            .bind(current.to_string()).bind(&recording).execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,title,error) VALUES(?,?,?,?,?,'OLD_ERROR')")
            .bind(current.to_string()).bind(&recording).bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string()).bind("Test").execute(&mut db).await.unwrap();
    }
    retire_satisfied(&mut db, device, &recording).await.unwrap();
    retire_satisfied(&mut db, device, &recording).await.unwrap();
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT device_id,download_error FROM auto_download_intents ORDER BY device_id",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert!(rows.contains(&(device.to_string(), None)));
    assert!(rows.contains(&(other.to_string(), Some("OLD_ERROR".into()))));
    let remaining: Vec<String> =
        sqlx::query_scalar("SELECT device_id FROM storage_discovery_downloads")
            .fetch_all(&mut db)
            .await
            .unwrap();
    assert_eq!(remaining, vec![other.to_string()]);
}

#[tokio::test]
async fn stale_availability_and_queue_are_found_in_same_profile_only() {
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("sync.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let other = Uuid::new_v4();
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO managed_audio(recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path) VALUES(?,?,'Fixture',4,?,1000,1,'wav','Artist/Album/Track.wav')")
        .bind(&id).bind(Uuid::new_v4().to_string()).bind(vec![1u8;32]).execute(&mut db).await.unwrap();
    sqlx::query("INSERT INTO cached_entities VALUES('availability',?,7,'{\"state\":\"missing\"}')")
        .bind(format!("{device}/{id}"))
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO outbox(op_id,kind,entity_id,base_version,payload,state,confirmed_revision) VALUES(?,'availability',?,1,'{\"state\":\"available\"}','acknowledged',2)")
        .bind(Uuid::new_v4().to_string()).bind(format!("{device}/{id}")).execute(&mut db).await.unwrap();
    sqlx::query(
        "INSERT INTO cached_entities VALUES('availability',?,7,'{\"state\":\"available\"}')",
    )
    .bind(format!("{other}/{id}"))
    .execute(&mut db)
    .await
    .unwrap();
    assert_eq!(
        candidates(&mut db, device, "").await.unwrap(),
        vec![id.clone()]
    );
    assert!(candidates(&mut db, other, "").await.unwrap().is_empty());
}
