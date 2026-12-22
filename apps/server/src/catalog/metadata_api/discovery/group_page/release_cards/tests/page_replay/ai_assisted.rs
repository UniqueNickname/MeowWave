use super::*;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

const AI_MONO_ART: &str =
    "https://apiv2.monochrome.st/default/proxy/mi/282168064454320128-1A02.jpg";
const AI_NE_ART: &str = "https://p2.music.126.net/L4ofD2OdVjxxh0jhbLysVw==/109951172762879056.jpg";

fn mono() -> Value {
    let mut album = monochrome();
    album["title"] = "Reimei Compass".into();
    album["artwork"] = AI_MONO_ART.into();
    album["artists"][0]["name"] = "Mori Calliope".into();
    album["artists"][0]["displayName"] = "Mori Calliope".into();
    album["tracks"][0]["title"] = "Reimei Compass".into();
    album["tracks"][0]["artists"] = album["artists"].clone();
    album["tracks"][0]["isrc"] = Value::Null;
    album["upc"] = Value::Null;
    album
}

fn ne() -> Value {
    let mut album = netease();
    album["name"] = "黎明Compass".into();
    album["artist"]["name"] = "森カリオペ".into();
    album["artists"][0]["name"] = "森カリオペ".into();
    album["picUrl"] = AI_NE_ART.into();
    album
}

#[tokio::test]
async fn artist_page_ai_accepts_a_proved_translated_single_and_replays_the_saved_pair() {
    run_case(false, false, Mode::Artist).await;
}

#[tokio::test]
async fn artist_page_ai_can_choose_a_card_before_unavailable_tracklists() {
    run_case(true, false, Mode::Artist).await;
}

#[tokio::test]
async fn focused_model_rechecks_omitted_embedded_title_with_full_tracklists() {
    run_case(false, true, Mode::Artist).await;
}

#[derive(Clone, Copy)]
enum Mode {
    Artist,
    Search,
    SearchConflict,
}

#[tokio::test]
async fn global_search_uses_focused_model_and_replays_same_edition_offline() {
    run_case(false, true, Mode::Search).await;
}

#[tokio::test]
async fn global_search_does_not_merge_on_missing_tracklists() {
    run_case(true, false, Mode::Search).await;
}

#[tokio::test]
async fn global_search_does_not_override_conflicting_track_counts() {
    run_case(false, false, Mode::SearchConflict).await;
}

fn search_result() -> DiscoveryResult {
    let card =
        |id: &str, key: &str, title: &str, name: &str, date: &str, art: &str| DiscoveryAlbum {
            import_track_count: None,
            id: id.into(),
            title: title.into(),
            artist: Some(DiscoveryArtist {
                name: name.into(),
                ..artist(key)
            }),
            artwork: Some(art.into()),
            release_date: Some(date.into()),
            release_type: Some("single".into()),
        };
    DiscoveryResult {
        albums: vec![
            card(
                MONO_ID,
                MONO_ARTIST,
                "Reimei Compass",
                "Mori Calliope",
                "2026-02-17",
                AI_MONO_ART,
            ),
            card(
                NETEASE_ID,
                NETEASE_ARTIST,
                "黎明Compass",
                "森カリオペ",
                "2026-02-18",
                AI_NE_ART,
            ),
        ],
        ..Default::default()
    }
}

async fn load(catalog: &Catalog, root: &str, mode: Mode) -> DiscoveryResult {
    if matches!(mode, Mode::Artist) {
        super::super::super::super::page(catalog, root)
            .await
            .unwrap()
            .unwrap()
    } else {
        let mut result = search_result();
        crate::catalog::metadata_api::discovery::search_albums::deduplicate(catalog, &mut result)
            .await;
        result
    }
}

async fn run_case(unavailable: bool, focused: bool, mode: Mode) {
    let _gate = crate::ai::TEST_MODEL_GATE.lock().await;
    let (_folder, database, root) = fixture_database().await;
    let blocked = Arc::new(AtomicBool::new(false));
    let mono_blocked = blocked.clone();
    let ne_blocked = blocked.clone();
    let monochrome = crate::metadata::monochrome::Monochrome::for_json_fixture(
        database.clone(),
        Arc::new(move |path| match path {
            "/artists/153555933190950912" => Ok(
                json!({"artistId":"153555933190950912","name":"Mori Calliope","albums":[mono()]}),
            ),
            "/releases/282168064454320128" if !mono_blocked.load(Ordering::SeqCst) => Ok(mono()),
            _ => Err(MetadataError::Unavailable),
        }),
    );
    let netease = crate::metadata::netease::Netease::for_json_fixture(
        database.clone(),
        Arc::new(move |path| match path {
            "api/artist/37231059" => {
                Ok(json!({"code":200,"artist":{"id":37231059,"name":"森カリオペ"},"hotSongs":[]}))
            }
            "api/search/get" => Ok(json!({"code":200,"result":{"albums":[ne()]}})),
            "api/v1/album/362597648" if !ne_blocked.load(Ordering::SeqCst) => {
                let mut album = ne();
                let mut songs = vec![
                    json!({"id":362597649_i64,"name":"黎明Compass","dt":243317,"ar":[{"id":37231059,"name":"森カリオペ"}],"al":ne()}),
                ];
                if matches!(mode, Mode::SearchConflict) {
                    album["size"] = 2.into();
                    songs.push(json!({"id":362597650_i64,"name":"Other track","dt":123000,"ar":[{"id":37231059,"name":"森カリオペ"}],"al":album}));
                }
                Ok(json!({"code":200,"album":album,"songs":songs}))
            }
            _ => Err(MetadataError::Unavailable),
        }),
    );
    let catalog = fixture_catalog(database.clone(), monochrome, netease);
    seed_test_cover(AI_MONO_ART, &cover(false));
    seed_test_cover(AI_NE_ART, &cover(false));
    let without = load(&catalog, &root, mode).await;
    assert_eq!(without.albums.len(), 2);
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let server = Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |Json(request): Json<Value>| {
            let counted = counted.clone();
            async move {
                let call = counted.fetch_add(1, Ordering::SeqCst);
                let input: Value =
                    serde_json::from_str(request["messages"][1]["content"].as_str().unwrap())
                        .unwrap();
                assert_eq!(input["pairs"].as_array().unwrap().len(), 1);
                let reply = if focused && call == 0 {
                    json!({"duplicates":[]})
                } else {
                    json!({"duplicates":[0]})
                };
                Json(json!({"choices":[{"message":{"content":reply.to_string()}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    sqlx::query("UPDATE ai_settings SET enabled=1,model='fixture',base_url=? WHERE id=1")
        .bind(url)
        .execute(&database)
        .await
        .unwrap();
    blocked.store(unavailable, Ordering::SeqCst);
    let with = load(&catalog, &root, mode).await;
    let expected =
        if matches!(mode, Mode::SearchConflict) || (unavailable && matches!(mode, Mode::Search)) {
            2
        } else {
            1
        };
    assert_eq!(with.albums.len(), expected);
    assert_eq!(with.release_card_aliases.len(), 2 - expected);
    if expected == 1 {
        assert_eq!(with.albums[0].title, "Reimei Compass");
        assert_eq!(with.release_card_aliases[NETEASE_ID], MONO_ID);
    }
    assert_eq!(calls.load(Ordering::SeqCst), if focused { 2 } else { 1 });
    task.abort();
    sqlx::query("UPDATE ai_settings SET enabled=0 WHERE id=1")
        .execute(&database)
        .await
        .unwrap();
    blocked.store(true, Ordering::SeqCst);
    let saved = load(&catalog, &root, mode).await;
    assert_eq!(saved.albums.len(), expected);
    assert_eq!(saved.release_card_aliases.len(), 2 - expected);
}
