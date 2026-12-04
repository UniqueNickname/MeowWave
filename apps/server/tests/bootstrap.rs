use argon2::{
    password_hash::{phc::PasswordHash, PasswordVerifier},
    Argon2,
};
use meowwave_server::{
    auth::{bootstrap_admin, BootstrapError},
    open_database,
};
use sqlx::SqlitePool;

const PASSWORD: &str = "this is a synthetic password";

async fn count(database: &SqlitePool, query: &'static str) -> i64 {
    sqlx::query_scalar(query).fetch_one(database).await.unwrap()
}

#[tokio::test]
async fn stores_only_a_verifiable_hash_and_records_the_creation() {
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("bootstrap.sqlite"))
        .await
        .unwrap();
    assert!(matches!(
        bootstrap_admin(&database, "owner", "too short").await,
        Err(BootstrapError::InvalidPassword)
    ));
    assert_eq!(count(&database, "SELECT count(*) FROM users").await, 0);

    bootstrap_admin(&database, "E\u{301}Straße", PASSWORD)
        .await
        .unwrap();
    let (name, key, hash, role, status): (String, String, String, String, String) =
        sqlx::query_as("SELECT username, username_key, password_hash, role, status FROM users")
            .fetch_one(&database)
            .await
            .unwrap();
    assert_eq!((name.as_str(), key.as_str()), ("ÉStraße", "éstrasse"));
    assert_eq!((role.as_str(), status.as_str()), ("admin", "active"));
    assert!(hash.starts_with("$argon2id$"));
    assert!(!hash.contains(PASSWORD));
    Argon2::default()
        .verify_password(PASSWORD.as_bytes(), &PasswordHash::new(&hash).unwrap())
        .unwrap();
    assert_eq!(
        count(
            &database,
            "SELECT count(*) FROM audit_log JOIN users ON users.id = actor_id
             WHERE action = 'bootstrap_admin' AND target_id = users.id AND outcome = 'success'",
        )
        .await,
        1
    );
    database.close().await;
}

#[tokio::test]
async fn concurrent_bootstrap_attempts_on_the_same_file_create_one_admin() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("race.sqlite");
    let first = open_database(&path).await.unwrap();
    let second = open_database(&path).await.unwrap();

    let (a, b) = tokio::join!(
        bootstrap_admin(&first, "Alice", PASSWORD),
        bootstrap_admin(&second, "Bob", PASSWORD)
    );
    assert!(matches!(
        (a, b),
        (Ok(()), Err(BootstrapError::AlreadyInitialized))
            | (Err(BootstrapError::AlreadyInitialized), Ok(()))
    ));
    assert_eq!(count(&first, "SELECT count(*) FROM users").await, 1);
    assert_eq!(count(&first, "SELECT count(*) FROM preferences").await, 1);
    assert_eq!(count(&first, "SELECT count(*) FROM audit_log").await, 1);
    first.close().await;
    second.close().await;
}

#[tokio::test]
async fn audit_failure_rolls_back_the_administrator() {
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("rollback.sqlite"))
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_audit BEFORE INSERT ON audit_log
         BEGIN SELECT RAISE(ABORT, 'audit unavailable'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert!(matches!(
        bootstrap_admin(&database, "owner", PASSWORD).await,
        Err(BootstrapError::Storage)
    ));
    assert_eq!(count(&database, "SELECT count(*) FROM users").await, 0);
    assert_eq!(
        count(&database, "SELECT count(*) FROM preferences").await,
        0
    );
    database.close().await;
}
