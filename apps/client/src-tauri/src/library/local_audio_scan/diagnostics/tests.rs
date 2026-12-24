use super::*;
use sqlx::Connection;

fn scope(directory: &std::path::Path) -> ProfileScope {
    ProfileScope {
        path: directory.join("sync.sqlite"),
        device: Uuid::new_v4(),
    }
}

#[test]
fn debug_gate_and_profile_isolation() {
    let folder = tempfile::tempdir().unwrap();
    let scope = scope(folder.path());
    let id = Uuid::new_v4();
    assert!(Report::start_enabled(&scope, id, false).is_none());
    assert!(!folder.path().join("import-logs").exists());
    let report = Report::start_enabled(&scope, id, true).unwrap();
    let before = std::fs::read(&report.path).unwrap();
    assert!(Report::start_enabled(&scope, id, false).is_none());
    assert_eq!(std::fs::read(&report.path).unwrap(), before);
    let another = ProfileScope {
        path: scope.path.clone(),
        device: Uuid::new_v4(),
    };
    let other = Report::start_enabled(&another, id, true).unwrap();
    assert_ne!(other.path, report.path);
}

#[test]
fn scan_and_matching_reports_preserve_observed_status_without_private_fields() {
    let folder = tempfile::tempdir().unwrap();
    let mut report = Report::start_enabled(&scope(folder.path()), Uuid::new_v4(), true).unwrap();
    for (name, flags, issues) in [
        ("missing.flac", review::RowFlag::Error, json!(["missing"])),
        (
            "already.flac",
            review::RowFlag::Duplicate,
            json!(["duplicate"]),
        ),
        ("song.flac", review::RowFlag::Ready, json!([])),
    ] {
        report.scanned(
            &serde_json::to_vec(&json!({
                "name": name, "issues": issues, "path": "C:/SECRET/source.flac",
                "file": {"sha256": "SECRET_DIGEST"},
                "tags": {"title": " Track ", "album": "Album", "artists": ["Artist"],
                    "duration_ms": 1000, "disc":1,"track":2,"cover": {"sha256":"SECRET_COVER"}}
            }))
            .unwrap(),
            flags,
        );
    }
    report.scan_end(ScanEnd::Completed);
    report.matching(
        vec![RowUpdate {
            index: 2,
            state: "conflict".to_owned(),
            issue: None,
            keys: json!({"title":"track","artists":["artist"],"album":"album"}),
            events: vec![json!({"stage":"ai","code":"DURATION_MISMATCH","count":1,
                "candidate":{"title":"https://SECRET/token","artists":["Artist"],"duration_ms":2000},
                "raw":"SECRET_PROVIDER"})],
        }],
        Some(Phase::Analyzed),
    );
    let raw = std::fs::read_to_string(&report.path).unwrap();
    assert!(!raw.contains("SECRET"));
    let value: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(value["files"][0]["filename"], "missing.flac");
    assert_eq!(value["files"][0]["scan_issues"][0], "missing");
    assert_eq!(value["files"][1]["scan_status"], "duplicate");
    assert_eq!(value["files"][2]["tags"]["title"], "Track");
    assert_eq!(value["files"][2]["matching"]["state"], "conflict");
    assert_eq!(
        value["files"][2]["matching"]["events"][0]["code"],
        "DURATION_MISMATCH"
    );
}

#[test]
fn copy_report_records_only_actual_queue_results_and_skips_disabled_writes() {
    tauri::async_runtime::block_on(async {
        let folder = tempfile::tempdir().unwrap();
        let scope = scope(folder.path());
        let mut db = SqliteConnection::connect(":memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE local_audio_import_jobs(id TEXT,device_id TEXT,scan_id TEXT,state TEXT,
                scan_total INTEGER,offer_to_storage INTEGER);
             CREATE TABLE local_audio_import_files(job_id TEXT,ordinal INTEGER,state TEXT,error TEXT,attempts INTEGER);",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let job = Uuid::new_v4().to_string();
        let scan = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO local_audio_import_jobs VALUES(?,?,?,'finished',2,1)")
            .bind(&job)
            .bind(scope.device.to_string())
            .bind(&scan)
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO local_audio_import_files VALUES(?,0,'done',NULL,1),(?,1,'failed','file_changed',2)")
            .bind(&job)
            .bind(&job)
            .execute(&mut db)
            .await
            .unwrap();
        copy_report_enabled(&scope, &mut db, &job, true, false).await;
        assert!(!folder.path().join("import-logs").exists());
        copy_report_enabled(&scope, &mut db, &job, true, true).await;
        let path = logs::directory(&scope.path, scope.device, true)
            .unwrap()
            .join(format!("local-copy-{job}.json"));
        let value: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(value["scan_id"], scan);
        assert_eq!(value["files"][0]["state"], "done");
        assert_eq!(value["files"][1]["error"], "file_changed");
        assert_eq!(value["files"][1]["attempts"], 2);
    });
}

#[test]
fn io_failure_is_best_effort() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("import-logs"), "not a directory").unwrap();
    let mut report = Report::start_enabled(&scope(folder.path()), Uuid::new_v4(), true).unwrap();
    assert!(report.failed);
    report.scan_end(ScanEnd::Completed);
    assert!(report.failed);
}
