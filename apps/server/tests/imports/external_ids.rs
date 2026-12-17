use super::*;

const SPOTIFY_ID: &str = "AbC123AbC123AbC123AbCZ";
const COLLISION: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e22";
const ISRC: &str = "USABC2600001";

async fn preview(app: &Router, token: &str, rows: Value) -> Value {
    let (status, result) = post_json(
        app,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({"source":"json","items":rows}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{result}");
    result["preview"].clone()
}

#[tokio::test]
async fn canonical_spotify_reference_survives_confirmation_and_redirects() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    seed_catalog(&db).await;
    let (_, auth) = login(&app, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = auth["access_token"].as_str().unwrap();
    let uri = format!("spotify:track:{SPOTIFY_ID}");
    let url = format!("https://open.spotify.com/track/{SPOTIFY_ID}?si=private");
    let result = preview(&app, token, json!([
        {"line_id":"first","provider_ref":url,"title":"Aurora","artists":["Aria"],"duration_ms":200000},
        {"line_id":"dup","provider_ref":uri,"title":"Aurora"}
    ])).await;
    assert_eq!(result["items"][0]["state"], "probable");
    assert_eq!(result["items"][0]["payload"]["provider_ref"], uri);
    assert_eq!(result["items"][1]["state"], "duplicate");
    let id = result["id"].as_str().unwrap();
    let (status, reply) = post_json(
        &app,
        &format!("/v1/me/imports/preview/{id}/confirm"),
        token,
        Some(Uuid::new_v4()),
        &json!({
            "playlist":{"id":Uuid::new_v4(),"title":"Spotify ID fixture","description":null},
            "resolutions":[{"line_id":"first","recording_id":RECORDING_AURORA}],
            "skip":[]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    let saved: String =
        sqlx::query_scalar("SELECT provider_ref FROM import_links WHERE source='spotify'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(saved, uri);
    let shared: i64 =
        sqlx::query_scalar("SELECT count(*) FROM catalog_external_ids WHERE provider='spotify'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(shared, 0);
    sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
        .bind(RECORDING_COMET_TWO)
        .bind(RECORDING_AURORA)
        .execute(&db)
        .await
        .unwrap();
    let result = preview(
        &app,
        token,
        json!([{"line_id":"repeat","provider_ref":uri}]),
    )
    .await;
    assert_eq!(result["items"][0]["state"], "exact");
    assert_eq!(result["items"][0]["recording"]["id"], RECORDING_COMET_TWO);
    assert_eq!(result["items"][0]["already_imported"], true);
}

#[tokio::test]
async fn known_metadata_ids_are_local_and_isrc_does_not_join_versions() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    seed_catalog(&db).await;
    let (_, auth) = login(&app, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = auth["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO catalog_external_ids (provider,entity_kind,external_id,recording_id) VALUES ('spotify','recording',?,?)")
        .bind(SPOTIFY_ID).bind(RECORDING_AURORA).execute(&db).await.unwrap();
    sqlx::query("UPDATE recordings SET version_kind='live' WHERE id=?")
        .bind(COLLISION)
        .execute(&db)
        .await
        .unwrap();
    for id in [RECORDING_AURORA, COLLISION, RECORDING_COMET_TWO] {
        sqlx::query("INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at) VALUES (?,'recording',?,'metadata',?,'musicbrainz',1,1)")
            .bind(Uuid::new_v4().to_string()).bind(id).bind(json!({"isrcs":[ISRC]}).to_string()).execute(&db).await.unwrap();
    }
    let result = preview(&app, token, json!([
        {"line_id":"exact","provider_ref":format!("spotify:track:{SPOTIFY_ID}")},
        {"line_id":"checked","title":"Comet","artists":["Aria"],"duration_ms":180500,"version_kind":"original","isrc":ISRC},
        {"line_id":"collision","title":"Comet","artists":["Aria"],"duration_ms":180500,"isrc":ISRC},
        {"line_id":"unknown","provider_ref":"spotify:track:ZbC123AbC123AbC123AbCZ"},
    ])).await;
    let rows = result["items"].as_array().unwrap();
    assert_eq!(rows[0]["recording"]["id"], RECORDING_AURORA);
    assert_eq!(rows[1]["recording"]["id"], RECORDING_COMET_TWO);
    assert_eq!(rows[2]["state"], "probable");
    assert_eq!(rows[3]["state"], "unmatched");
}
