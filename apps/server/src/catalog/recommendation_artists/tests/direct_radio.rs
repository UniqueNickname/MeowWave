use super::*;

#[tokio::test]
async fn provider_radio_imports_artists_absent_from_related_list() {
    let directory = tempfile::tempdir().unwrap();
    let database = crate::open_database(&directory.path().join("direct-radio.sqlite"))
        .await
        .unwrap();
    let app = provider_routes().route(
        "/artist/101/radio",
        get(|| async {
            Json(json!({"data": [track(31, "Outside library", 303, "Radio artist")]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let discovery = Deezer::for_local_test(listener.local_addr().unwrap());
    let provider = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let catalog = test_catalog(database.clone(), discovery);
    let data = catalog
        .discovery
        .as_ref()
        .unwrap()
        .artist_radio("101")
        .await
        .unwrap();
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let seed = store(&mut tx, data, now_ms().unwrap()).await.unwrap();
    let titles: Vec<String> = sqlx::query_scalar(
        "SELECT r.title FROM recommendation_artist_relations e
         JOIN recording_credits c ON c.artist_id = e.related_artist_id
         JOIN recordings r ON r.id = c.recording_id
         WHERE e.artist_id = ?",
    )
    .bind(seed.id)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert!(titles.iter().any(|title| title == "Outside library"));
    tx.commit().await.unwrap();
    provider.abort();
}
