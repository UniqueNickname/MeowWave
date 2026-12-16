use std::fs;

use meowwave_storage::{Kind, Storage};

const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

#[tokio::test]
async fn staging_is_idempotent_and_node_identity_survives_restart() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("fixture");
    fs::write(&source, b"abc").unwrap();
    let mut store = Storage::open(root.path(), 100, 0).await.unwrap();
    let identity = store.node_id().to_owned();
    assert!(Storage::open(root.path(), 100, 0).await.is_err());
    store.stage(Kind::Audio, &source, HASH).await.unwrap();
    store.stage(Kind::Audio, &source, HASH).await.unwrap();
    assert!(store
        .stage(Kind::Audio, &source, "../fixture")
        .await
        .is_err());
    store.close().await;
    let mut store = Storage::open(root.path(), 100, 0).await.unwrap();
    assert_eq!(store.node_id(), identity);
    let object = root
        .path()
        .join("audio")
        .join("ba")
        .join(format!("{HASH}.blob"));
    fs::write(&object, b"xyz").unwrap();
    store.reconcile().await.unwrap();
    assert!(store.stage(Kind::Audio, &source, HASH).await.is_err());
    assert_eq!(fs::read(object).unwrap(), b"xyz");
    store.close().await;
}

#[tokio::test]
async fn wrong_digest_and_insufficient_budget_do_not_publish_files() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("fixture");
    fs::write(&source, b"abc").unwrap();
    let mut store = Storage::open(root.path(), 2, 0).await.unwrap();
    assert!(store.stage(Kind::Audio, &source, HASH).await.is_err());
    store.close().await;
    let mut store = Storage::open(root.path(), 100, 0).await.unwrap();
    let wrong = "0".repeat(64);
    assert!(store.stage(Kind::Audio, &source, &wrong).await.is_err());
    let path = root
        .path()
        .join("audio")
        .join("00")
        .join(format!("{wrong}.blob"));
    assert!(!path.exists());
    store.close().await;
}

#[tokio::test]
async fn runtime_open_can_start_before_local_reconciliation() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("fixture");
    std::fs::write(&source, b"abc").unwrap();
    let mut storage = Storage::open(root.path(), 100, 0).await.unwrap();
    storage.stage(Kind::Audio, &source, HASH).await.unwrap();
    storage.close().await;

    // Damage is detected at reconciliation, not as a precondition for
    // opening the runtime that sends the first heartbeat.
    let object = root
        .path()
        .join("audio")
        .join(&HASH[..2])
        .join(format!("{HASH}.blob"));
    fs::write(&object, b"bad").unwrap();
    let storage = Storage::open_runtime(root.path(), 100, 0).await.unwrap();
    let database = sqlx::sqlite::SqlitePoolOptions::new()
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(root.path().join("storage.sqlite")),
        )
        .await
        .unwrap();
    let state = || async {
        sqlx::query_scalar::<_, String>("SELECT state FROM staged_objects WHERE digest = ?")
            .bind(HASH)
            .fetch_one(&database)
            .await
            .unwrap()
    };
    assert_eq!(state().await, "verified_bytes");
    storage.reconcile().await.unwrap();
    assert_eq!(state().await, "corrupt");
    database.close().await;
    storage.close().await;
}
