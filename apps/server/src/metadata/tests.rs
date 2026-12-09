use super::*;

#[test]
fn escapes_query_and_bounds_pagination() {
    assert_eq!(recording_query("Лунная волна", Some("A \"B\""), 25).unwrap(),
        "recording:\"Лунная волна\" AND artist:\"A \\\"B\\\"\"");
    assert!(recording_query("title", None, 501).is_err());
    assert!(recording_query("", None, 0).is_err());
    assert!(recording_query("a\nb", None, 0).is_err());
}

#[test]
fn normalizes_core_fields_without_retaining_unknown_supplemental_data() {
    let page: RecordingPage = serde_json::from_value(serde_json::json!({
        "count":1,"offset":0,"recordings":[{
            "id":"00000000-0000-0000-0000-000000000001",
            "title":"夜","length":123456,"tags":[{"name":"tag"}],
            "artist-credit":[{"name":"Artist","joinphrase":"",
                "artist":{"id":"00000000-0000-0000-0000-000000000002","name":"Artist"}}]
        }]
    })).unwrap();
    assert_eq!(page.recordings[0].title, "夜");
    assert_eq!(page.recordings[0].artist_credit[0].name, "Artist");
    assert!(!serde_json::to_string(&page).unwrap().contains("tags"));
}

#[tokio::test]
async fn cache_survives_reopen_and_negative_entries_expire() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("metadata.sqlite");
    let database = crate::open_database(&path).await.unwrap();
    let provider = MusicBrainz::new(database.clone(), "test@example.invalid").unwrap();
    provider.store("fixture", &Some("saved"), POSITIVE_TTL).await.unwrap();
    provider.store::<String>("negative", &None, NEGATIVE_TTL).await.unwrap();
    let negative = provider.cached::<String>("negative", false).await.unwrap().unwrap();
    assert!(negative.data.is_none());
    sqlx::query("UPDATE metadata_provider_cache SET observed_at=0, expires_at=0 WHERE cache_key='negative'")
        .execute(&database).await.unwrap();
    assert!(provider.cached::<String>("negative", true).await.unwrap().is_none());
    drop(provider);
    database.close().await;
    let database = crate::open_database(&path).await.unwrap();
    let provider = MusicBrainz::new(database, "test@example.invalid").unwrap();
    assert_eq!(provider.cached::<String>("fixture", false).await.unwrap().unwrap().data.as_deref(), Some("saved"));
}
