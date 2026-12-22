use super::*;

#[tokio::test]
async fn retries_only_missing_yandex_rows_in_the_original_order_and_replays_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let (status, response) = post_json(&router, "/v1/me/imports/preview", token, None, &json!({
        "source":"yandex", "items":[
            {"line_id":"first","title":"Aurora","artists":["Aria"],"recording_id":RECORDING_AURORA,"provider_ref":"yandex:1"},
            {"line_id":"missing","title":"Comet","artists":["Aria"],"provider_ref":"yandex:2"},
            {"line_id":"last","title":"Comet","artists":["Aria"],"recording_id":"4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22","provider_ref":"yandex:3"}
        ]
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{response}");
    let preview = response["preview"]["id"].as_str().unwrap();
    let playlist = Uuid::new_v4();
    let (status, result) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &json!({
            "playlist":{"id":playlist,"title":"Auto","description":null},
            "resolutions":[], "skip":["missing"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    assert_eq!(result["imported"].as_array().unwrap().len(), 2);
    let path = format!("/v1/me/imports/preview/{preview}/retry-yandex");
    let request = json!({"resolutions":[{"line_id":"missing","recording_id":RECORDING_COMET_TWO}]});
    let key = Uuid::new_v4();
    let (status, result) = post_json(&router, &path, token, Some(key), &request).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["imported"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["line_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["first", "missing", "last"]
    );
    assert_eq!(result["skipped"], json!([]));
    let (_, replay) = post_json(&router, &path, token, Some(key), &request).await;
    assert_eq!(replay, result);
    let order: Vec<String> = sqlx::query_scalar("SELECT recording_id FROM playlist_items WHERE playlist_id=? AND deleted_at IS NULL ORDER BY order_key")
        .bind(playlist.to_string()).fetch_all(&database).await.unwrap();
    assert_eq!(
        order,
        [
            RECORDING_AURORA,
            RECORDING_COMET_TWO,
            "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22"
        ]
    );
    let (status, _) = post_json(&router, &path, token, Some(Uuid::new_v4()), &request).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
