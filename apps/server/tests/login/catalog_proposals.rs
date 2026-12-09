use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, propose, protected, setup, PASSWORD};

#[tokio::test]
async fn publishes_metadata_once_and_keeps_conflicting_versions_separate() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let key = Uuid::new_v4();
    let studio = json!({
        "title": "Cafe\u{0301} Live",
        "artists": ["Гость", "主奏"],
        "version_kind": "studio",
        "duration_ms": 120000,
        "external_ids": { "isrc": "USABC2500001" },
        "provenance": "embedded_tags"
    });
    let (left, right) = tokio::join!(
        propose(&router, Some(token), key, &studio),
        propose(&router, Some(token), key, &studio)
    );
    assert_eq!(left.0, StatusCode::CREATED);
    assert_eq!(left, right);
    let published = left.1;
    assert_eq!(published["title"], studio["title"]);
    assert_eq!(published["artists"][0]["name"], "Гость");
    assert_eq!(published["artists"][1]["name"], "主奏");
    assert!(published.get("provenance").is_none());
    assert!(published.get("external_ids").is_none());

    let mut live = studio.clone();
    live["version_kind"] = json!("live");
    let (status, error) = propose(&router, Some(token), key, &live).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "IDEMPOTENCY_MISMATCH");
    let (status, other) = propose(&router, Some(token), Uuid::new_v4(), &live).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(other["id"], published["id"]);

    let evidence: Vec<(String, String, f64)> = sqlx::query_as(
        "SELECT field, origin, confidence FROM metadata_evidence WHERE entity_id = ? ORDER BY field",
    ).bind(published["id"].as_str().unwrap()).fetch_all(&database).await.unwrap();
    assert_eq!(
        evidence
            .iter()
            .map(|(field, _, _)| field.as_str())
            .collect::<Vec<_>>(),
        ["artists", "duration_ms", "isrc", "title", "version_kind"]
    );
    assert!(evidence
        .iter()
        .all(|(_, origin, confidence)| origin == "embedded_tags" && *confidence == 0.0));

    // The operation result remains replayable even after the canonical metadata changes.
    sqlx::query("UPDATE recordings SET title = 'Corrected' WHERE id = ?")
        .bind(published["id"].as_str().unwrap())
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &studio).await,
        (StatusCode::CREATED, published)
    );
    let (_, catalog) = protected(&router, Method::GET, "/v1/catalog/recordings", Some(token)).await;
    assert_eq!(catalog["items"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn rejects_inactive_and_invalid_proposals_and_rolls_back_partial_writes() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let key = Uuid::new_v4();
    let entry = json!({"title": "Track", "artists": ["Artist"], "version_kind": "original", "provenance": "manual"});
    assert_eq!(
        propose(&router, None, key, &entry).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut invalid = entry.clone();
    invalid["external_ids"] = json!({"url": "https://example.test"});
    assert_eq!(
        propose(&router, Some(token), key, &invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query("UPDATE users SET status = 'must_change_password'")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE users SET status = 'active'")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER reject_receipt BEFORE INSERT ON recording_receipts
         BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let counts: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings), (SELECT count(*) FROM artists),
                (SELECT count(*) FROM metadata_evidence), (SELECT count(*) FROM change_log)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (0, 0, 0, 0));
    sqlx::query("DROP TRIGGER reject_receipt")
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        propose(&router, Some(token), key, &entry).await.0,
        StatusCode::CREATED
    );
}

#[tokio::test]
async fn external_source_identity_survives_repeated_publication() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let proposal = json!({
        "title": "External track",
        "artists": ["Artist"],
        "version_kind": "unknown",
        "provenance": "manual",
        "source": {"provider": "youtube", "external_key": "abcdefghijk"}
    });
    let (status, first) = propose(&router, Some(token), Uuid::new_v4(), &proposal).await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, another_device) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let other_token = another_device["access_token"].as_str().unwrap();
    let mut changed = proposal.clone();
    changed["title"] = json!("Another title");
    let (status, second) = propose(&router, Some(other_token), Uuid::new_v4(), &changed).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(first, second);
    let path = format!(
        "/v1/catalog/recordings/{}/sources",
        first["id"].as_str().unwrap()
    );
    let (status, sources) = protected(&router, Method::GET, &path, Some(other_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sources["items"][0]["external_key"], "abcdefghijk");
    assert_eq!(
        sources["items"][0]["entitlement"],
        "user_permission_required"
    );
    assert_eq!(sources["items"][0]["availability"], "unknown");
    assert_eq!(sources["has_more"], false);
    assert_eq!(
        protected(&router, Method::GET, &path, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let lookup =
        "/v1/catalog/sources/lookup?provider=youtube&external_keys=abcdefghijk,ABCDEFGHIJK";
    let (status, matches) = protected(&router, Method::GET, lookup, Some(other_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        matches["items"],
        json!([{
            "external_key": "abcdefghijk",
            "recording": first,
        }])
    );
    assert_eq!(
        protected(&router, Method::GET, lookup, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        protected(
            &router,
            Method::GET,
            "/v1/catalog/sources/lookup?provider=youtube&external_keys=abcdefghijk,abcdefghijk",
            Some(token),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let mut invalid = proposal.clone();
    invalid["source"]["external_key"] = json!("https://example.test");
    assert_eq!(
        propose(&router, Some(token), Uuid::new_v4(), &invalid)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings), (SELECT count(*) FROM recording_sources),
                (SELECT count(*) FROM change_log WHERE kind = 'recording')",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(counts, (1, 1, 1));

    let mut cloud = proposal.clone();
    cloud["title"] = json!("Another recording");
    cloud["source"] = json!({"provider":"soundcloud","external_key":"12345678901"});
    let (status, cloud_track) = propose(&router, Some(token), Uuid::new_v4(), &cloud).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_ne!(cloud_track["id"], first["id"]);
    let (_, repeated) = propose(&router, Some(other_token), Uuid::new_v4(), &cloud).await;
    assert_eq!(repeated, cloud_track);
    let path = format!(
        "/v1/catalog/recordings/{}/sources",
        cloud_track["id"].as_str().unwrap()
    );
    let (status, sources) = protected(&router, Method::GET, &path, Some(token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sources["items"][0]["provider"], "soundcloud");
    assert_eq!(sources["items"][0]["external_key"], "12345678901");

    let (status, matches) = protected(
        &router,
        Method::GET,
        "/v1/catalog/sources/lookup?provider=soundcloud&external_keys=12345678901",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(matches["items"][0]["recording"], cloud_track);
    cloud["source"]["external_key"] = json!("0123");
    assert_eq!(
        propose(&router, Some(token), Uuid::new_v4(), &cloud)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
