use super::super::*;

async fn read_node(router: &Router, owner: &str) -> Value {
    let (status, nodes) = call_key(
        router,
        Method::GET,
        "/v1/admin/storage/nodes",
        Some(owner),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    nodes["items"][0].clone()
}

#[tokio::test]
async fn nullable_worker_settings_can_be_cleared_without_resetting_omitted_fields() {
    let directory = tempfile::tempdir().unwrap();
    let (_database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    paired_node(
        &router,
        &owner,
        node,
        "https://worker.example",
        Some("external"),
        Some("Original"),
    )
    .await;
    let path = format!("/v1/admin/storage/nodes/{node}");
    for (patch, expected) in [
        (
            json!({"preferred": true, "max_concurrent_jobs": 6}),
            json!(["Original", true, 6]),
        ),
        (json!({}), json!(["Original", true, 6])),
        (json!({"display_name": null}), json!([null, true, 6])),
        (
            json!({"display_name": "Renamed"}),
            json!(["Renamed", true, 6]),
        ),
        (
            json!({"max_concurrent_jobs": null}),
            json!(["Renamed", true, null]),
        ),
        (
            json!({"preferred": false}),
            json!(["Renamed", false, null]),
        ),
        (
            json!({"preferred": null}),
            json!(["Renamed", false, null]),
        ),
    ] {
        let (status, _) = call_key(
            &router,
            Method::PUT,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&patch),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{patch}");
        let item = read_node(&router, &owner).await;
        assert_eq!(
            json!([
                item["display_name"],
                item["preferred"],
                item["max_concurrent_jobs"],
            ]),
            expected,
            "{patch}"
        );
    }
    for invalid in [
        json!({"display_name": ""}),
        json!({"max_concurrent_jobs": 0}),
        json!({"max_concurrent_jobs": 17}),
        json!({"max_concurrent_jobs": "6"}),
        json!({"unknown": null}),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                &path,
                Some(&owner),
                Some(Uuid::new_v4()),
                Some(&invalid)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
}

#[tokio::test]
async fn worker_settings_receipts_distinguish_omission_from_null() {
    let directory = tempfile::tempdir().unwrap();
    let (_database, router) = setup(directory.path()).await;
    let owner = owner_token(&router).await;
    let node = Uuid::new_v4();
    paired_node(
        &router,
        &owner,
        node,
        "https://worker.example",
        Some("external"),
        Some("Original"),
    )
    .await;
    let path = format!("/v1/admin/storage/nodes/{node}");
    let key = Uuid::new_v4();
    for (patch, expected) in [
        (json!({"preferred": true}), StatusCode::NO_CONTENT),
        (json!({"preferred": true}), StatusCode::NO_CONTENT),
        (
            json!({"preferred": true, "display_name": null}),
            StatusCode::CONFLICT,
        ),
        (
            json!({"preferred": true, "max_concurrent_jobs": null}),
            StatusCode::CONFLICT,
        ),
    ] {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                &path,
                Some(&owner),
                Some(key),
                Some(&patch)
            )
            .await
            .0,
            expected
        );
    }
    let item = read_node(&router, &owner).await;
    assert_eq!(item["display_name"], "Original");
    assert_eq!(item["preferred"], true);
}
