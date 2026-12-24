use super::support::{protected, setup};
use axum::http::{Method, StatusCode};
use uuid::Uuid;

#[tokio::test]
async fn public_server_identity_survives_reopen_but_is_distinct_for_new_databases() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let (status, first) = protected(&router, Method::GET, "/v1/server/info", None).await;
    assert_eq!(status, StatusCode::OK);
    let id = Uuid::parse_str(first["server_id"].as_str().unwrap()).unwrap();
    assert_eq!(id.get_version_num(), 4);
    assert_eq!(first["api_version"], "1.0.0");
    drop(router);
    db.close().await;
    let db = meowwave_server::open_database(&dir.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = meowwave_server::auth::auth_router(db, &dir.path().join("test-signing-key"))
        .await
        .unwrap();
    assert_eq!(
        protected(&router, Method::GET, "/v1/server/info", None)
            .await
            .1,
        first
    );
    let dir2 = tempfile::tempdir().unwrap();
    let (_, router2) = setup(dir2.path()).await;
    assert_ne!(
        protected(&router2, Method::GET, "/v1/server/info", None)
            .await
            .1["server_id"],
        first["server_id"]
    );
}
