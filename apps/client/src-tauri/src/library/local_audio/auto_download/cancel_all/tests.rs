use super::*;

#[tokio::test]
async fn bulk_cancel_is_scoped_and_suppresses_hidden_automatic_reasons() {
    let directory = tempfile::tempdir().unwrap();
    let mut db =
        crate::library::profile_db::open_database(&directory.path().join("profile.sqlite"))
            .await
            .unwrap();
    let device = Uuid::new_v4();
    let other = Uuid::new_v4();
    let recording = Uuid::new_v4().to_string();
    let playlist = Uuid::new_v4().to_string();
    let item = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,'{}')")
        .bind(&recording)
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cached_entities VALUES ('playlist',?,1,?)")
        .bind(&playlist)
        .bind(serde_json::json!({"id":playlist,"title":"Fixture","revision":1}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cached_entities VALUES ('playlist_item',?,1,?)").bind(&item).bind(serde_json::json!({"id":item,"playlist_id":playlist,"recording_id":recording,"position":0}).to_string()).execute(&mut db).await.unwrap();
    for (owner, suffix) in [(device, "a"), (other, "b")] {
        sqlx::query("INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,title) VALUES(?,?,?,?,?)")
            .bind(owner.to_string()).bind(&recording).bind(format!("storage:{suffix}")).bind(suffix).bind("Fixture").execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO local_file_queue(operation_id,device_id,recording_id,source_path,title) VALUES(?,?,?,?,?)")
            .bind(format!("local-file:{suffix}")).bind(owner.to_string()).bind(&recording).bind("source.wav").bind("Fixture").execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO provider_observations(device_id,provider,external_key,operation_id,payload,recording_id,download_requested,download_error) VALUES(?,?,?,?,?,?,1,'retry')")
            .bind(owner.to_string()).bind("youtube").bind(suffix).bind(format!("external:{suffix}")).bind("{}").bind(&recording).execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO playlist_download_intents(device_id,playlist_id) VALUES(?,?)")
            .bind(owner.to_string())
            .bind(&playlist)
            .execute(&mut db)
            .await
            .unwrap();
    }
    cancel_rows(&mut db, device).await.unwrap();
    cancel_rows(&mut db, device).await.unwrap();
    for query in [
        "SELECT device_id FROM storage_discovery_downloads",
        "SELECT device_id FROM local_file_queue",
    ] {
        let owner: String = sqlx::query_scalar(query).fetch_one(&mut db).await.unwrap();
        assert_eq!(owner, other.to_string());
    }
    let requests: Vec<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT device_id,download_requested,download_error FROM provider_observations",
    )
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert!(requests.contains(&(device.to_string(), 0, None)));
    assert!(requests.contains(&(other.to_string(), 1, Some("retry".into()))));
    let suppressed: i64 = sqlx::query_scalar(
        "SELECT suppressed FROM auto_download_intents WHERE device_id=? AND recording_id=?",
    )
    .bind(device.to_string())
    .bind(&recording)
    .fetch_one(&mut db)
    .await
    .unwrap();
    assert_eq!(suppressed, 1);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM playlist_download_tracks")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(count, 2);
}
