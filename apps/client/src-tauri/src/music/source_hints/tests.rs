use super::*;
use crate::{library::profile_db::open_database, music::MusicProvider};

#[test]
fn localized_title_matches_only_the_verified_alias_and_correct_version() {
    let mut candidate: CandidateKey = serde_json::from_value(serde_json::json!({
        "id": "123", "artist": "ATLUS Sound Team", "title": "Normal -jingle-",
        "duration_ms": 49000
    }))
    .unwrap();
    let mut track = ExternalTrack {
        provider: MusicProvider::Youtube,
        external_id: "abcdefghijk".into(),
        title: "通常 -jingle-".into(),
        channel: Some("ATLUS Sound Team - Topic".into()),
        artists: Vec::new(),
        duration_ms: Some(48_000),
    };
    assert!(!candidate.matches(&track));
    candidate.search_aliases.push(SearchAlias {
        title: track.title.clone(),
        artist: "アトラスサウンドチーム".into(),
        album: None,
    });
    assert!(candidate.matches(&track));
    track.title = "通常 -jingle- (Live)".into();
    assert!(!candidate.matches(&track));
    track.title = "通常 -jingle-".into();
    track.duration_ms = Some(60_000);
    assert!(!candidate.matches(&track));
    track.duration_ms = Some(48_000);
    track.channel = Some("Other Artist".into());
    assert!(!candidate.matches(&track));
}

#[tokio::test]
async fn hints_survive_reopen_expire_and_remain_profile_local() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("first.sqlite");
    let mut db = open_database(&path).await.unwrap();
    let track = ExternalTrack {
        provider: MusicProvider::HitmosFm,
        external_id: "123".into(),
        title: "Song".into(),
        channel: Some("Artist".into()),
        artists: Vec::new(),
        duration_ms: Some(180000),
    };
    let now = MAX_AGE_MS + 100;
    store(&mut db, "key", &track, now).await.unwrap();
    drop(db);
    let mut db = open_database(&path).await.unwrap();
    assert_eq!(
        read(&mut db, "key", now + 1)
            .await
            .unwrap()
            .unwrap()
            .external_id,
        "123"
    );
    assert!(read(&mut db, "key", now + MAX_AGE_MS + 1)
        .await
        .unwrap()
        .is_none());
    let mut other = open_database(&root.path().join("second.sqlite"))
        .await
        .unwrap();
    assert!(read(&mut other, "key", now + 1).await.unwrap().is_none());
}
