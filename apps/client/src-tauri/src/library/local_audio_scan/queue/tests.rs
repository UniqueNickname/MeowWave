use super::*;

fn seed(origin: &str) -> Seed {
    Seed {
        ordinal: 0,
        recording_id: Uuid::new_v4(),
        path: vec![65, 0],
        root: vec![66, 0],
        size: 7,
        digest: vec![13; 32],
        duration: 1_000,
        origin: Some(origin.to_owned()),
    }
}

async fn open(path: &std::path::Path) -> SqliteConnection {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true);
    SqliteConnection::connect_with(&options).await.unwrap()
}

#[test]
fn confirmed_job_is_idempotent_and_keeps_provenance_after_restart() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("jobs.sqlite");
        let mut db = open(&file).await;
        sqlx::query("CREATE TABLE managed_audio (id INTEGER)")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0076_local_audio_import_jobs.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0077_bulk_import_storage_offers.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0078_local_audio_import_scan_total.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let device = Uuid::new_v4();
        let scan = Uuid::new_v4();
        let id = enqueue(&mut db, device, scan, 42, true, 3, vec![seed("Monochrome")])
            .await
            .unwrap();
        assert_eq!(
            enqueue(&mut db, device, scan, 42, false, 3, vec![seed("Other")])
                .await
                .unwrap(),
            id
        );
        assert!(status(&mut db, Uuid::new_v4(), Some(&id))
            .await
            .unwrap()
            .is_none());

        let first = claim(&mut db, device).await.unwrap().unwrap();
        assert!(claim(&mut db, device).await.unwrap().is_none());
        assert!(advance(&mut db, &first, "copying").await.unwrap());
        db.close().await.unwrap();
        let mut db = open(&file).await;
        recover(&mut db, device).await.unwrap();
        let again = claim(&mut db, device).await.unwrap().unwrap();
        assert_eq!(again.file_key, first.file_key);
        assert_eq!(again.attempts, 2);
        assert!(again.offer_to_storage);
        assert_eq!(again.declared_origin.as_deref(), Some("Monochrome"));
        assert!(finish(&mut db, &first, Ok(Some("stale"))).await.is_err());
        assert!(advance(&mut db, &again, "copying").await.unwrap());
        assert!(advance(&mut db, &again, "committing").await.unwrap());
        finish(&mut db, &again, Ok(Some("asset"))).await.unwrap();
        let view = status(&mut db, device, Some(&id)).await.unwrap().unwrap();
        assert_eq!(view.scan_id, scan.to_string());
        assert_eq!(view.scan_total, Some(3));
        assert_eq!(
            (view.state.as_str(), view.imported, view.imported_bytes),
            ("finished", 1, 7)
        );
        assert!(serde_json::to_value(view)
            .unwrap()
            .get("source_path")
            .is_none());
    });
}

#[test]
fn pause_cancel_and_retry_are_revision_checked_and_keep_finished_files() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let mut db = open(&directory.path().join("jobs.sqlite")).await;
        sqlx::query("CREATE TABLE managed_audio (id INTEGER)")
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0076_local_audio_import_jobs.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0077_bulk_import_storage_offers.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../../migrations/0078_local_audio_import_scan_total.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let device = Uuid::new_v4();
        let mut second = seed("Nyaa.si");
        second.ordinal = 1;
        let id = enqueue(
            &mut db,
            device,
            Uuid::new_v4(),
            7,
            false,
            2,
            vec![seed("Monochrome"), second],
        )
        .await
        .unwrap();
        let uuid = Uuid::parse_str(&id).unwrap();
        let first = claim(&mut db, device).await.unwrap().unwrap();
        finish(&mut db, &first, Ok(Some("asset"))).await.unwrap();
        assert!(control(&mut db, device, uuid, 0, Action::Pause)
            .await
            .is_err());
        control(&mut db, device, uuid, 1, Action::Pause)
            .await
            .unwrap();
        assert!(claim(&mut db, device).await.unwrap().is_none());
        control(&mut db, device, uuid, 2, Action::Cancel)
            .await
            .unwrap();
        assert!(claim(&mut db, device).await.unwrap().is_none());
        control(&mut db, device, uuid, 3, Action::Retry)
            .await
            .unwrap();
        let remaining = claim(&mut db, device).await.unwrap().unwrap();
        assert_ne!(first.file_key, remaining.file_key);
        assert_eq!(remaining.declared_origin.as_deref(), Some("Nyaa.si"));
        finish(&mut db, &remaining, Err("file_changed"))
            .await
            .unwrap();
        let view = status(&mut db, device, Some(&id)).await.unwrap().unwrap();
        assert_eq!(
            (view.imported, view.failed, view.state.as_str()),
            (1, 1, "finished")
        );
    });
}
