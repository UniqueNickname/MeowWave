use std::process::Command;

#[test]
fn verifies_sqlite_on_a_file_and_can_run_again() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("probe.sqlite");

    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_sqlite-probe"))
            .arg(&database)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains("SQLite "));
        assert!(stdout.contains("WAL, foreign keys, FTS5: OK"));
    }

    assert!(database.is_file());
}

#[test]
fn fails_when_database_cannot_be_opened() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sqlite-probe"))
        .arg(directory.path().join("missing").join("probe.sqlite"))
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}

#[test]
fn requires_one_database_path() {
    let output = Command::new(env!("CARGO_BIN_EXE_sqlite-probe"))
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
}
