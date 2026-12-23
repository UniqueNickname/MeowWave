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
    // The actual item list is authoritative: a title edit advances revision,
    // while a track replacement must still be rejected as a real conflict.
    sqlx::query("UPDATE playlists SET title='Renamed',revision=revision+1 WHERE id=?")
        .bind(playlist.to_string())
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("UPDATE playlist_items SET recording_id=? WHERE playlist_id=? AND recording_id=?")
        .bind(RECORDING_COMET_TWO)
        .bind(playlist.to_string())
        .bind(RECORDING_AURORA)
        .execute(&database)
        .await
        .unwrap();
    let (status, conflict) = post_json(&router, &path, token, Some(key), &request).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["code"], "SYNC_CONFLICT");
    sqlx::query("UPDATE playlist_items SET recording_id=? WHERE playlist_id=? AND recording_id=?")
        .bind(RECORDING_AURORA)
        .bind(playlist.to_string())
        .bind(RECORDING_COMET_TWO)
        .execute(&database)
        .await
        .unwrap();
    let (status, result) = post_json(&router, &path, token, Some(key), &request).await;
    assert_eq!(result["playlist"]["title"], "Renamed");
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
    let (status, mismatch) = post_json(
        &router,
        &path,
        token,
        Some(key),
        &json!({
            "resolutions":[{"line_id":"missing","recording_id":RECORDING_AURORA}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(mismatch["code"], "IDEMPOTENCY_MISMATCH");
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
    let (status, rekeyed) = post_json(&router, &path, token, Some(Uuid::new_v4()), &request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        rekeyed, result,
        "same line with a new key does not change playlist revision or duplicate tracks"
    );
    let (status, conflict) = post_json(
        &router,
        &path,
        token,
        Some(Uuid::new_v4()),
        &json!({
            "resolutions":[{"line_id":"missing","recording_id":RECORDING_AURORA}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "SYNC_CONFLICT");
}

#[tokio::test]
async fn automatic_playlists_are_visible_empty_then_fill_before_analysis_finishes() {
    for source in ["yandex", "csv", "json", "m3u", "m3u8"] {
        check_progressive_import(source).await;
    }
}

async fn check_progressive_import(source: &str) {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let (status, response) = post_json(&router, "/v1/me/imports/preview", token, None, &json!({
        "source":source,"items":[
            {"line_id":"first","title":"Aurora","artists":["Aria"],"recording_id":RECORDING_AURORA,"provider_ref":format!("{source}:1")},
            {"line_id":"second","title":"Comet","artists":["Aria"],"recording_id":RECORDING_COMET_TWO,"provider_ref":format!("{source}:2")}
        ]
    })).await;
    assert_eq!(status, StatusCode::CREATED);
    let preview = response["preview"]["id"].as_str().unwrap();
    let playlist = Uuid::new_v4();
    let (status, result) = post_json(
        &router,
        &format!("/v1/me/imports/preview/{preview}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &json!({"playlist":{"id":playlist,"title":"Live import"},
        "resolutions":[],"skip":["first","second"]}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    assert_eq!(result["playlist"]["id"], playlist.to_string());
    assert_eq!(result["playlist"]["item_count"], 0);
    let path = format!("/v1/me/imports/preview/{preview}/retry-yandex");
    let first = json!({"resolutions":[{"line_id":"first","recording_id":RECORDING_AURORA}]});
    let key = Uuid::new_v4();
    let (status, one) = post_json(&router, &path, token, Some(key), &first).await;
    assert_eq!(status, StatusCode::OK, "{one}");
    assert_eq!(one["playlist"]["item_count"], 1);
    let original: (String, i64) = sqlx::query_as(
        "SELECT id,order_key FROM playlist_items WHERE playlist_id=? AND recording_id=?",
    )
    .bind(playlist.to_string())
    .bind(RECORDING_AURORA)
    .fetch_one(&database)
    .await
    .unwrap();
    let (status, replay) = post_json(&router, &path, token, Some(key), &first).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay, one);
    let (status, two) = post_json(
        &router,
        &path,
        token,
        Some(Uuid::new_v4()),
        &json!({"resolutions":[{"line_id":"second","recording_id":RECORDING_COMET_TWO}]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{two}");
    assert_eq!(two["playlist"]["item_count"], 2);
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT id,order_key FROM playlist_items WHERE playlist_id=? ORDER BY order_key",
    )
    .bind(playlist.to_string())
    .fetch_all(&database)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0], original);
    assert!(rows[1].1 > rows[0].1);
    let links: Vec<(String, String)> =
        sqlx::query_as("SELECT source,provider_ref FROM import_links ORDER BY provider_ref")
            .fetch_all(&database)
            .await
            .unwrap();
    assert_eq!(
        links,
        [
            (source.to_owned(), format!("{source}:1")),
            (source.to_owned(), format!("{source}:2"))
        ]
    );
}
