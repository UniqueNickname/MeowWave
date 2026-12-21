use super::*;

fn query() -> LyricsQuery {
    LyricsQuery {
        title: "Night train".into(),
        artist: "Signal".into(),
        album: None,
        duration_ms: Some(9000),
        external_id: Some("GBUM72000001".into()),
        version_kind: Some("original".into()),
    }
}

fn row() -> LrcRedRecording {
    LrcRedRecording {
        isrc: "GBUM72000001".into(),
        title: "Night train".into(),
        artist: "Signal".into(),
        duration_ms: 9000,
        version_kind: Some("original".into()),
    }
}

const FIXTURE: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><p begin="1s" end="2s"><span begin="0s" end="1s">Native fixture</span></p></body></tt>"#;

#[test]
fn decodes_only_a_verified_recording_without_granting_display_or_storage() {
    let decoded = decode_candidate(&query(), &row(), FIXTURE).unwrap();
    assert_eq!(decoded.response.original, FIXTURE);
    assert_eq!(decoded.response.text.format, LyricsFormat::Lrc);
    let meta = decoded.response.metadata.unwrap();
    assert_eq!(meta.external_id.as_deref(), Some("GBUM72000001"));
    assert_eq!(meta.quality_flags, [QualityFlag::WordTiming]);
    assert!(!policy(false).can_fetch());
    assert!(!policy(false).can_read_offline());
}

#[test]
fn fails_closed_on_incompatible_version_duration_artist_and_identifier() {
    let mut catalog = row();
    catalog.version_kind = Some("live".into());
    assert_eq!(
        decode_candidate(&query(), &catalog, FIXTURE).err(),
        Some(LyricsError::LyricsNotFound)
    );
    catalog = row();
    catalog.duration_ms += 2100;
    assert!(decode_candidate(&query(), &catalog, FIXTURE).is_err());
    catalog = row();
    catalog.artist = "Other".into();
    assert!(decode_candidate(&query(), &catalog, FIXTURE).is_err());
    catalog = row();
    catalog.isrc = "GBUM72000002".into();
    assert!(decode_candidate(&query(), &catalog, FIXTURE).is_err());
}
