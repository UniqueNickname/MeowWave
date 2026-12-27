//! Deterministic native entry-point tests. No requests leave the fixture transport.
use crate::{
    provider_registry::{
        central::{SourceId, SourceOperation, SourceRule, SourceSnapshot},
        policy::DeviceSourcePolicies,
    },
    source_resolution::{SearchPlan, SearchPolicy},
    transport::fixture::{run, Step},
    MusicError, MusicProvider, MusicSearchProvider,
};
use serde_json::{json, Value};
use std::collections::HashSet;

const ARTIST: &str = "Fixture Artist";
const TITLE: &str = "Fixture Track";

fn step(
    method: &'static str,
    host: &'static str,
    path: &'static str,
    body: impl Into<Vec<u8>>,
) -> Step {
    Step {
        method,
        host,
        path,
        content_type: "application/json",
        body: body.into(),
    }
}

fn mp3(host: &'static str, path: &'static str) -> Step {
    let mut sample = vec![0; 2048];
    sample[..3].copy_from_slice(b"ID3");
    Step {
        content_type: "audio/mpeg",
        ..step("GET", host, path, sample)
    }
}

fn discover_only(
    provider: MusicSearchProvider,
    id: SourceId,
    mode: SearchPolicy,
) -> crate::ExternalTrack {
    let snapshot = SourceSnapshot {
        hitmos_mirrors: None,
        version: 1,
        rules: [SourceOperation::Playback, SourceOperation::Download]
            .map(|operation| SourceRule {
                operation,
                source: id,
                enabled: true,
                priority: 0,
            })
            .to_vec(),
    };
    let effective = DeviceSourcePolicies::default().intersect(&snapshot);
    let policy = if mode == SearchPolicy::Download {
        effective.download
    } else {
        effective.playback
    };
    let plan = SearchPlan::new(ARTIST, TITLE, 136_000, [], None, mode);
    let mut tried = HashSet::new();
    let (selected, query) = plan.next_permitted_query(&policy, &mut tried).unwrap();
    assert_eq!(selected, provider);
    assert_eq!(query, format!("{ARTIST} {TITLE}"));
    assert!(plan.next_permitted_query(&policy, &mut tried).is_none());
    let results = selected
        .search_for(&query, &plan.titles(), || true)
        .unwrap();
    let [result] = &results[..] else {
        panic!("one candidate expected, got {}", results.len())
    };
    assert!(plan.matches(result));
    result.clone()
}

fn bandcamp_page(downloadable: bool) -> Step {
    let detail = json!({
        "item_type":"track", "id":42, "artist":ARTIST,
        "current":{"minimum_price":0},
        "freeDownloadPage":"https://bandcamp.com/download?type=track&id=42",
        "trackinfo":[{"track_id":42,"title":TITLE,"duration":136,"streaming":1,
            "is_downloadable":downloadable,"file":{"mp3-128":"https://t4.bcbits.com/stream/test"}}]
    });
    step(
        "GET",
        "fixture.bandcamp.com",
        "/track/one",
        format!("<div data-tralbum='{detail}'>"),
    )
}

fn bandcamp_search() -> Step {
    step(
        "POST",
        "bandcamp.com",
        "/api/bcsearch_public_api/1/autocomplete_elastic",
        json!({"auto":{"results":[{"type":"t","id":42,"name":TITLE,"band_name":ARTIST,
            "item_url_path":"https://fixture.bandcamp.com/track/one"}]}})
        .to_string(),
    )
}

fn bandcamp_file_page() -> Step {
    let data = json!({"download_items":[{"type":"track","item_id":42,
        "page_url":"https://fixture.bandcamp.com/track/one","band_enabled":1,
        "payment_type":"free","downloads":{"mp3-320":{
            "url":"https://popplers5.bandcamp.com/download/track?id=42&enc=mp3-320"}}}]});
    step(
        "GET",
        "bandcamp.com",
        "/download",
        format!("<div data-blob='{data}'>"),
    )
}

#[test]
fn bandcamp_uses_separate_stream_and_download_routes() {
    let permanent = tempfile::tempdir().unwrap();
    run(vec![
        bandcamp_search(), bandcamp_page(true),
        bandcamp_page(true), mp3("t4.bcbits.com", "/stream/test"),
        bandcamp_search(), bandcamp_page(true),
        bandcamp_page(true), bandcamp_file_page(),
        step("GET", "popplers5.bandcamp.com", "/statdownload/track", json!({
            "result":"ok","download_url":"https://p4.bcbits.com/download/track/test/mp3-320/42?id=42"
        }).to_string()),
        mp3("p4.bcbits.com", "/download/track/test/mp3-320/42"),
        bandcamp_page(false), mp3("t4.bcbits.com", "/stream/test"),
        bandcamp_page(false),
    ], vec![], || {
        let find = |mode| discover_only(MusicSearchProvider::Bandcamp, SourceId::Bandcamp, mode);
        let track = find(SearchPolicy::Playback);
        let stream = track.provider.prepare_playback(&track.external_id, TITLE, |_| true).unwrap();
        let stream_path = stream.path.clone();
        assert!(!stream_path.starts_with(permanent.path()));
        drop(stream);
        assert!(!stream_path.exists());

        let track = find(SearchPolicy::Download);
        let file = track.provider.prepare_exact_download(&track.external_id, "", permanent.path(), |_| true).unwrap();
        assert!(file.path.starts_with(permanent.path()));
        assert_eq!(file.expected_duration_ms, Some(136_000));
        assert!(MusicProvider::Bandcamp.prepare_playback(&track.external_id, TITLE, |_| true).is_ok());
        assert!(matches!(
            MusicProvider::Bandcamp.prepare_exact_download(&track.external_id, "", permanent.path(), |_| true),
            Err(MusicError::ProviderUnavailable)
        ));
    });
}

fn netease_track(fee: u8) -> Value {
    json!({"id":123,"name":TITLE,"artists":[{"name":ARTIST}],"duration":136000,"status":0,"fee":fee})
}

fn netease_search(fee: u8) -> Step {
    step(
        "GET",
        "music.163.com",
        "/api/search/get",
        json!({"code":200,"result":{
            "songs":[netease_track(fee)]
        }})
        .to_string(),
    )
}

fn netease_detail(fee: u8) -> Step {
    step(
        "GET",
        "music.163.com",
        "/api/song/detail/",
        json!({"code":200,
            "songs":[netease_track(fee)]
        })
        .to_string(),
    )
}

fn netease_grant() -> (String, Vec<u8>) {
    (
        "https://music.163.com/song?id=123".into(),
        serde_json::to_vec(&json!({
            "id":"123", "duration":136, "url":"https://m701.music.126.net/fixture.mp3",
            "ext":"mp3", "format_id":"standard"
        }))
        .unwrap(),
    )
}

#[test]
fn netease_stream_only_track_never_reaches_the_download_transport() {
    let _fixture_lock = crate::netease::TEST_FLOW.lock().unwrap();
    let permanent = tempfile::tempdir().unwrap();
    run(
        vec![
            netease_search(0),
            netease_detail(0),
            mp3("m701.music.126.net", "/fixture.mp3"),
            netease_search(0),
            netease_detail(0),
            mp3("m701.music.126.net", "/fixture.mp3"),
            netease_detail(8),
            mp3("m701.music.126.net", "/fixture.mp3"),
            netease_detail(8),
        ],
        vec![netease_grant(), netease_grant(), netease_grant()],
        || {
            let select =
                |mode| discover_only(MusicSearchProvider::Netease, SourceId::Netease, mode);
            let track = select(SearchPolicy::Playback);
            let stream = track
                .provider
                .prepare_playback(&track.external_id, TITLE, |_| true)
                .unwrap();
            let stream_path = stream.path.clone();
            assert!(!stream_path.starts_with(permanent.path()));
            drop(stream);
            assert!(!stream_path.exists());

            let track = select(SearchPolicy::Download);
            let file = track
                .provider
                .prepare_exact_download(&track.external_id, "", permanent.path(), |_| true)
                .unwrap();
            assert!(file.path.starts_with(permanent.path()));
            assert_eq!(file.expected_duration_ms, Some(136_000));
            assert!(MusicProvider::Netease
                .prepare_playback(&track.external_id, TITLE, |_| true)
                .is_ok());
            assert!(matches!(
                MusicProvider::Netease.prepare_exact_download(
                    &track.external_id,
                    "",
                    permanent.path(),
                    |_| true
                ),
                Err(MusicError::ProviderUnavailable)
            ));
        },
    );
}

#[test]
fn hitmo_and_soundcloud_dispatch_in_policy_order_and_stop_at_the_winner() {
    let artist = "Kevin MacLeod";
    let title = "Sneaky Snitch";
    let query = format!("{artist} {title}");
    let soundcloud = format!("scsearch10:{query}");
    let source = |provider, priority| SourceRule {
        operation: SourceOperation::Download,
        source: provider,
        enabled: true,
        priority,
    };
    let search = |hitmo_first: bool| {
        let rules = [
            source(SourceId::HitmosFm, if hitmo_first { 0 } else { 1 }),
            source(SourceId::Soundcloud, if hitmo_first { 1 } else { 0 }),
        ];
        let snapshot = SourceSnapshot {
            hitmos_mirrors: None,
            version: 1,
            rules: rules.to_vec(),
        };
        let device: DeviceSourcePolicies =
            serde_json::from_str(r#"{"download":{"youtube":{"enabled":false}}}"#).unwrap();
        let policy = device.intersect(&snapshot).download;
        let plan = SearchPlan::new(artist, title, 136_000, [], None, SearchPolicy::Download);
        let mut tried = HashSet::new();
        while let Some((provider, query)) = plan.next_permitted_query(&policy, &mut tried) {
            if provider
                .search_for(&query, &plan.titles(), || true)
                .unwrap()
                .iter()
                .any(|row| plan.matches(row))
            {
                return provider;
            }
        }
        panic!("no exact match");
    };
    let hitmo = || {
        let row = json!({"title":title,"artist":artist,"duration":136,"id":10438673,
            "download":"https://dw1.hitmos.fm/fixture.mp3"});
        step(
            "GET",
            "hitmos.fm",
            "/search",
            format!("self.__next_f.push({})", json!([1, row.to_string()])),
        )
    };
    let sc = |entries: Value| {
        (
            soundcloud.clone(),
            serde_json::to_vec(&json!({"entries": entries})).unwrap(),
        )
    };
    let winner =
        || sc(json!([{"id":"12345","title":title,"track":title,"artist":artist,"duration":136}]));
    run(vec![hitmo()], vec![], || {
        assert_eq!(search(true), MusicSearchProvider::HitmosFm);
        assert_eq!(crate::transport::fixture::contacts(), ["hitmos.fm"]);
    });
    run(vec![hitmo()], vec![sc(json!([]))], || {
        assert_eq!(search(false), MusicSearchProvider::HitmosFm);
        assert_eq!(
            crate::transport::fixture::contacts(),
            [soundcloud.as_str(), "hitmos.fm"]
        );
    });
    run(
        ["hitmos.fm", "hitmos.pro", "hitmo.net"]
            .into_iter()
            .map(|host| step("GET", host, "/search", ""))
            .collect(),
        vec![winner()],
        || {
            assert_eq!(search(true), MusicSearchProvider::Soundcloud);
            assert_eq!(
                crate::transport::fixture::contacts(),
                ["hitmos.fm", "hitmos.pro", "hitmo.net", soundcloud.as_str()]
            );
        },
    );
    run(vec![], vec![winner()], || {
        assert_eq!(search(false), MusicSearchProvider::Soundcloud);
        assert_eq!(crate::transport::fixture::contacts(), [soundcloud.as_str()]);
    });
}

#[test]
fn canceled_prefetch_opens_no_provider_transport() {
    run(vec![], vec![], || {
        for (provider, key) in [
            (MusicProvider::Bandcamp, "42:fixture/one"),
            (MusicProvider::Netease, "123"),
            (MusicProvider::HitmosFm, "42"),
            (MusicProvider::Soundcloud, "42"),
            (MusicProvider::Youtube, "abcdefghijk"),
        ] {
            assert_eq!(
                provider.probe_while(key, || false),
                Err(MusicError::ProviderFailed)
            );
        }
    });
}
