use super::*;
use serde_json::json;

fn song(id: u64, fee: Option<u8>, privilege: serde_json::Value) -> Song {
    serde_json::from_value(json!({
        "id": id, "fee": fee, "name": "小半 (Live)", "artists": [{"name":"陳粒"}],
        "duration": 297_240, "status": 0, "privilege": privilege
    }))
    .unwrap()
}

#[test]
fn free_and_stream_only_entitlements_are_independent() {
    let unrestricted = song(1, Some(0), serde_json::Value::Null);
    assert_eq!(unrestricted.duration(true), Some(297_240));
    let stream = song(2, Some(8), serde_json::Value::Null);
    assert!(stream.duration(false).is_some());
    assert!(stream.duration(true).is_none());
    assert!(song(3, Some(8), json!({"pl": 128000, "dl": 128000}))
        .duration(true)
        .is_some());
    assert!(song(4, Some(0), json!({"pl": 128000, "dl": 0}))
        .duration(true)
        .is_none());
    for restricted in [Some(1), Some(4), None] {
        assert!(song(5, restricted, json!(null)).duration(false).is_none());
    }
}

#[test]
fn rejects_preview_unavailable_and_wrong_id_preserves_unicode() {
    let mut preview = song(1, Some(0), json!(null));
    preview.audition = Some(json!({"start":0,"end":30}));
    assert!(preview.track().is_none());
    assert!(song(2, Some(0), json!({"st": -200})).track().is_none());
    assert!(exact_song(vec![song(2, Some(0), json!(null))], "1").is_err());
    let track = exact_song(vec![song(2, Some(0), json!(null))], "2")
        .unwrap()
        .track()
        .unwrap();
    assert_eq!(track.title, "小半 (Live)");
    assert_eq!(track.artists, ["陳粒"]);
}

#[test]
fn canceled_request_never_starts_and_statuses_remain_distinguishable() {
    let _fixture_lock = TEST_FLOW.lock().unwrap();
    assert!(matches!(
        search("小半", || false),
        Err(MusicError::ProviderFailed)
    ));
    assert_eq!(status_error(403, None), MusicError::ProviderUnavailable);
    assert_eq!(status_error(504, None), MusicError::ProviderTimeout);
    assert_eq!(
        status_error(429, Some(Duration::from_secs(1))),
        MusicError::DiscoveryBusy
    );
    assert!(in_cooldown());
    *COOLDOWN.lock().unwrap() = None;
}
