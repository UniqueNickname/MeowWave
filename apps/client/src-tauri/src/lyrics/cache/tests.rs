use super::*;
use meowwave_native_music::lyrics::{lrclib::lrclib_provider, LyricsFormat, LyricsLine};
use sqlx::Connection;

#[test]
fn cache_respects_recording_metadata_and_both_license_policies() {
    tauri::async_runtime::block_on(async {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(include_str!("../../../migrations/0019_text_cache.sql"))
            .execute(&mut db)
            .await
            .unwrap();
        let recording = Uuid::new_v4();
        let mut policy = lrclib_provider(true);
        let query = LyricsQuery {
            title: "song".into(),
            artist: "artist".into(),
            album: None,
            duration_ms: Some(180_000),
            external_id: None,
            version_kind: Some("original".into()),
        };
        let resolved = ResolvedLyrics {
            text: LyricsText {
                format: LyricsFormat::Lrc,
                lines: vec![LyricsLine {
                    timestamp_ms: Some(0),
                    text: "fixture".into(),
                }],
                offset_ms: 100,
            },
            original: "[offset:100]".into(),
            metadata: None,
        };
        write(&mut db, recording, &policy, &query, &resolved)
            .await
            .unwrap();
        assert_eq!(
            read(&mut db, recording, &policy, Some(&query))
                .await
                .unwrap(),
            Some(resolved.text.clone())
        );
        let mut other = query.clone();
        other.title = "other".into();
        assert!(read(&mut db, recording, &policy, Some(&other))
            .await
            .unwrap()
            .is_none());
        assert!(read(&mut db, Uuid::new_v4(), &policy, None)
            .await
            .unwrap()
            .is_none());
        policy.enabled = false;
        assert!(read(&mut db, recording, &policy, None)
            .await
            .unwrap()
            .is_some());
        policy.license.allow_offline = false;
        assert!(read(&mut db, recording, &policy, None)
            .await
            .unwrap()
            .is_none());
        policy.license.allow_offline = true;
        sqlx::query("UPDATE text_cache SET expires_at = 0")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(read(&mut db, recording, &policy, None)
            .await
            .unwrap()
            .is_none());
        sqlx::query("UPDATE text_cache SET expires_at = NULL, payload = json_set(payload, '$.rights.allow_cache', json('false'))")
            .execute(&mut db)
            .await
            .unwrap();
        assert!(read(&mut db, recording, &policy, None)
            .await
            .unwrap()
            .is_none());
    });
}

#[test]
fn unknown_enrichment_does_not_destroy_legacy_lyrics_or_offset() {
    let payload = serde_json::json!({
        "query": {"title":"Fixture","artist":"Artist","album":null,"duration_ms":15000,"external_id":null},
        "text": {"format":"lrc","lines":[{"timestamp_ms":1000,"text":"original"}],"offset_ms":-500},
        "original": "legacy payload",
        "rights":{"allow_display":true,"allow_cache":true,"allow_offline":true,"allow_commercial":false},
        "metadata":{"schema_revision":999,"kind":"other"}
    });
    let entry: Entry = serde_json::from_value(payload).unwrap();
    assert!(entry.valid(None));
    assert!(entry.metadata.is_none());
    assert_eq!(entry.text.offset_ms, -500);
    assert_eq!(entry.original, "legacy payload");
}
