use super::*;
use crate::metadata::deezer::DiscoveryArtist;

pub(super) fn evidence() -> AliasEvidence {
    AliasEvidence {
        track: DiscoveryTrack {
            id: "123".into(),
            title: "Normal -jingle-".into(),
            artist: DiscoveryArtist {
                id: "456".into(),
                name: "ATLUS Sound Team".into(),
                artwork: None,
                release_count: None,
            },
            contributors: None,
            album: None,
            duration_ms: 49_000,
            explicit: Some(false),
            search_aliases: None,
        },
        isrc: Some("JPABC2400001".into()),
        disc: Some(1),
        position: Some(5),
        upc: Some("0123456789012".into()),
        track_count: Some(29),
    }
}

#[test]
fn same_isrc_and_length_are_required_and_ambiguous_recordings_are_rejected() {
    let isrc = "JPABC2400001";
    assert!(valid_isrc(isrc));
    assert!(!valid_isrc("JPABC240000x"));
    let row = serde_json::json!({
        "title":"通常 -jingle-", "length":48000, "isrcs":[isrc],
        "artist-credit":[{"name":"ATLUS Sound Team"}]
    });
    let data = serde_json::json!({"recordings":[row]});
    let exact = musicbrainz_recording(&data, isrc, 49_000).unwrap();
    let aliases = musicbrainz_aliases(exact, &evidence().track);
    assert_eq!(aliases[0].title, "通常 -jingle-");
    assert!(musicbrainz_recording(&data, "JPABC2400002", 49_000).is_none());
    assert!(musicbrainz_recording(&data, isrc, 60_000).is_none());
    let ambiguous = serde_json::json!({"recordings":[row, row]});
    assert!(musicbrainz_recording(&ambiguous, isrc, 49_000).is_none());
}

#[test]
fn localized_release_requires_the_exact_collection_position_and_duration() {
    let album = serde_json::json!({
        "wrapperType":"collection","collectionType":"Album","collectionId":1,"trackCount":29
    });
    let track = serde_json::json!({
        "wrapperType":"track","kind":"song","collectionId":1,
        "discNumber":1,"trackNumber":5,"trackTimeMillis":48000,
        "artistName":"ATLUS Sound Team","trackName":"通常 -jingle-",
        "collectionName":"デビルサバイバー オーバークロック オリジナル・サウンドトラック"
    });
    let data = serde_json::json!({"results":[album,track]});
    let mut evidence = evidence();
    assert_eq!(
        itunes_alias(&data, &evidence).unwrap().title,
        "通常 -jingle-"
    );
    evidence.position = Some(9);
    assert!(itunes_alias(&data, &evidence).is_none());
    evidence.position = Some(5);
    evidence.track.duration_ms = 80_000;
    assert!(itunes_alias(&data, &evidence).is_none());
    evidence.track.duration_ms = 49_000;
    evidence.track_count = Some(30);
    assert!(itunes_alias(&data, &evidence).is_none());
}
