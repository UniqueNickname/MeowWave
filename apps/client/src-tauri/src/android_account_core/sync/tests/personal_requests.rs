use super::*;

#[test]
fn android_album_artwork_resolves_the_catalog_id_without_importing() {
    let io = StoreTest::new();
    io.login(Uuid::new_v4(), Uuid::new_v4());
    let id = Uuid::new_v4();
    let artist_id = Uuid::new_v4();
    io.auth.reply(200, json!({"id": id}));
    io.auth
        .reply(200, json!({"artwork":"data:image/jpeg;base64,abc"}));
    let core = AccountCore(&io);
    let response = core
        .browse(browse::Browse::AlbumArtwork {
            artist_id,
            id: "12".into(),
        })
        .unwrap();
    assert_eq!(response["artwork"], "data:image/jpeg;base64,abc");
    assert_eq!(io.actions.borrow().last().unwrap(), "remember_artwork");
    assert_eq!(io.args.borrow()["id"], id.to_string());
    assert!(io.calls.borrow()[0]
        .0
        .ends_with("/v1/catalog/artwork-target/release/12"));
    assert!(io.calls.borrow()[1]
        .0
        .ends_with(&format!("/v1/catalog/releases/{id}/artwork")));
    assert!(core
        .browse(browse::Browse::AlbumArtwork {
            artist_id,
            id: "../invalid".into()
        })
        .is_err());
    assert_eq!(io.calls.borrow().len(), 2);
    io.auth.reply(200, json!({"id":null}));
    io.auth.reply(200, json!({"artwork":"thumbnail"}));
    let image = core
        .browse(browse::Browse::AlbumArtwork {
            artist_id,
            id: "15".into(),
        })
        .unwrap();
    assert_eq!(image["artwork"], "thumbnail");
    assert!(io.calls.borrow()[3].0.ends_with(&format!(
        "/v1/catalog/artists/{artist_id}/albums/15/artwork"
    )));
    assert!(io.pending.borrow().is_empty());
}

#[test]
fn android_personal_radio_is_fixed_and_cached_reads_do_not_contact_server() {
    let io = StoreTest::new();
    io.login(Uuid::new_v4(), Uuid::new_v4());
    let id = Uuid::new_v4();
    let op = Uuid::new_v4();
    let core = AccountCore(&io);
    let radio = |cache_only| personal::Personal::Radio {
        seed_kind: personal::SeedKind::Artist,
        seed_id: id,
        operation_id: op,
        cache_only,
    };
    io.auth
        .reply(201, json!({"items":[],"snapshot_revision":1}));
    let value = core.personal(radio(false)).unwrap();
    assert_eq!(value["cached"], false);
    let count = io.calls.borrow().len();
    assert_eq!(io.calls.borrow().last().unwrap().1, Some(op));
    assert_eq!(
        io.calls.borrow().last().unwrap().2,
        json!({"kind":"radio","seed_kind":"artist","seed_id":id}).into()
    );
    assert_eq!(core.personal(radio(true)).unwrap()["cached"], true);
    assert_eq!(io.calls.borrow().len(), count);
    assert!(io.pending.borrow().is_empty());
}

#[test]
fn android_media_work_uses_session_and_never_caches_diagnostics() {
    let io = StoreTest::new();
    io.login(Uuid::new_v4(), Uuid::new_v4());
    let core = AccountCore(&io);
    let request = || personal::Personal::MediaWork {
        kind: personal::MediaWorkKind::Lyrics,
    };
    io.auth
        .reply(200, json!({"enabled":true,"total":1,"items":[]}));
    assert_eq!(core.personal(request()).unwrap()["total"], 1);
    let last = io.calls.borrow().last().unwrap().clone();
    assert_eq!(last.0, "https://music.example.test/v1/me/media-work/lyrics");
    assert!(last.1.is_none() && last.2.is_none());
    assert_eq!(
        io.auth.calls.borrow().last().unwrap().1.as_deref(),
        Some("A".repeat(43).as_str())
    );
    assert!(io.personal_cache.borrow().is_empty());
    io.auth.error(AccountError("SERVER_UNREACHABLE"));
    assert_eq!(
        core.personal(request()).unwrap_err(),
        AccountError("SERVER_UNREACHABLE")
    );
    assert!(io.personal_cache.borrow().is_empty() && io.pending.borrow().is_empty());
}

#[test]
fn android_background_lookup_uses_raw_digest_and_never_requests_generation() {
    let io = StoreTest::new();
    io.login(Uuid::new_v4(), Uuid::new_v4());
    let core = AccountCore(&io);
    let profile = core.playback_profile().unwrap();
    let id = Uuid::new_v4();
    let digest = "4".repeat(64);
    let output = "5".repeat(64);
    io.auth.reply(200,json!({"artwork":"data:image/jpeg;base64,thumbnail","source_digest":digest,"source_size":123}));
    io.auth
        .reply(200, json!({"grant":null,"state":"lookup_miss"}));
    assert!(core
        .background_for(profile, browse::ArtworkKind::Release, id)
        .unwrap()
        .is_none());
    assert_eq!(
        io.calls.borrow().last().unwrap().2,
        Some(json!({"source_digest":digest,"size_bytes":123,"lookup_only":true}))
    );
    io.auth.reply(200,json!({"grant":{"ticket":format!("mw-storage-v1.Zml4dHVyZQ.{}","A".repeat(86)),"endpoint":"https://storage.example.test/","object_key":output,"size_bytes":200,"mime_type":"image/webp","expires_at_ms":10000},"state":"ready"}));
    let grant = core
        .background_lookup(profile, digest.clone(), 123)
        .unwrap()
        .unwrap();
    assert!(serde_json::to_value(grant).unwrap()["url"]
        .as_str()
        .unwrap()
        .ends_with(&format!("/v1/objects/artwork/{output}")));
    let count = io.calls.borrow().len();
    assert!(core
        .background_lookup(profile, "invalid".into(), 123)
        .is_err());
    assert_eq!(io.calls.borrow().len(), count);
    assert!(io.pending.borrow().is_empty());
}
