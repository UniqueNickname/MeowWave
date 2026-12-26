use super::*;
use crate::android_account_core::{
    downloads::{DownloadControl, DownloadWork},
    tests::FakeIo,
    AccountView,
};

fn login(io: &FakeIo) -> PlaybackProfile {
    let core = AccountCore(io);
    assert!(matches!(core.status().unwrap(), AccountView::SignedOut));
    let server = Uuid::new_v4();
    let account = Uuid::new_v4();
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    core.login("https://music.example.test/", "User", "ValidPassword123")
        .unwrap();
    PlaybackProfile::new(server, account)
}
fn verify_online(io: &FakeIo, profile: PlaybackProfile) {
    // The test profile is derived from the genuine login and account vault.
    let encoded = serde_json::to_value(profile).unwrap();
    io.identity(serde_json::from_value(encoded["server"].clone()).unwrap());
    io.reply(
        200,
        json!({"id":encoded["account"],"username":"Listener","status":"active"}),
    );
}

#[test]
fn acquisition_transport_keeps_order_empty_and_missing_distinct() {
    let io = FakeIo::new();
    let profile = login(&io);
    let core = AccountCore(&io);
    assert!(core.download_identity().unwrap().0 == profile);
    let recording = Uuid::new_v4();
    let operation = Uuid::new_v4();
    for preferences in [
        Some(vec![AudioSource::Flacora, AudioSource::Monochrome]),
        Some(vec![]),
        None,
    ] {
        verify_online(&io, profile);
        io.reply(
            200,
            json!({"accepted":true,"source_preferences":preferences,"status":"queued"}),
        );
        let reply = core
            .request_download_sources(profile, recording, operation, preferences.clone())
            .unwrap();
        assert_eq!(reply.source_preferences, preferences);
        let calls = io.calls.borrow();
        let (url, bearer, body) = calls.last().unwrap();
        assert_eq!(
            url,
            &format!("https://music.example.test/v1/storage/download-requests/{recording}")
        );
        assert!(bearer.is_some());
        let body = body.as_ref().unwrap();
        assert_eq!(body["operation_id"], json!(operation));
        match preferences {
            Some(items) => assert_eq!(body["source_preferences"], json!(items)),
            None => assert!(body.get("source_preferences").is_none()),
        }
    }
    let count = io.calls.borrow().len();
    assert_eq!(
        core.request_download_sources(
            profile,
            recording,
            operation,
            Some(vec![AudioSource::Youtube, AudioSource::Youtube])
        )
        .err(),
        Some(AccountError("VALIDATION_FAILED"))
    );
    assert_eq!(
        core.request_download_sources(
            PlaybackProfile::new(Uuid::new_v4(), Uuid::new_v4()),
            recording,
            operation,
            None
        )
        .err(),
        Some(AccountError("AUTH_FORBIDDEN"))
    );
    assert_eq!(io.calls.borrow().len(), count);
}

#[test]
fn diagnostics_use_scoped_read_only_routes_and_strip_secrets() {
    let io = FakeIo::new();
    let profile = login(&io);
    let core = AccountCore(&io);
    verify_online(&io, profile);
    io.reply(200,json!({"version":3,"rules":[{"source":"flacora","operation":"download","enabled":false,"priority":1}],"secret":"never exposed"}));
    let policy = core.download_source_policy(profile).unwrap();
    assert!(!policy.rules[0].enabled);
    assert!(!serde_json::to_string(&policy).unwrap().contains("secret"));
    let operation = Uuid::new_v4();
    verify_online(&io, profile);
    io.reply(200,json!({"job":{"status":"running","provider":"flacora","stage":"downloading","bytes":3,"error_code":null,"url":"https://must-not-persist.test"}}));
    let status = core.download_source_status(profile, operation).unwrap();
    assert_eq!(
        status.job.as_ref().unwrap().provider,
        Some(AudioSource::Flacora)
    );
    let work = DownloadWork::AcquisitionStatus {
        recording_id: Uuid::new_v4(),
        attempt: Uuid::new_v4(),
        diagnostics: status,
    };
    assert!(!serde_json::to_string(&work).unwrap().contains("https://"));
    let calls = io.calls.borrow();
    assert!(calls.iter().any(
        |(url, _, body)| url.ends_with("/v1/storage/download-source-policy") && body.is_none()
    ));
    assert_eq!(
        calls.last().unwrap().0,
        format!("https://music.example.test/v1/storage/downloads/{operation}")
    );
    assert!(calls.iter().all(|(url, _, _)| !url.contains("/admin/")));
}

#[test]
fn source_configuration_rejects_unknown_duplicate_or_missing_ids() {
    let valid = json!({"action":"configure_sources","inherit_server":false,"order":["monochrome","flacora","bandcamp","netease","hitmos_fm","soundcloud","youtube"],"enabled":["flacora"]});
    let command: DownloadControl = serde_json::from_value(valid.clone()).unwrap();
    assert!(command.validate().is_ok());
    let mut invalid = valid.clone();
    invalid["order"] = json!(["flacora", "youtube"]);
    assert!(serde_json::from_value::<DownloadControl>(invalid)
        .unwrap()
        .validate()
        .is_err());
    let mut invalid = valid.clone();
    invalid["enabled"] = json!(["flacora", "flacora"]);
    assert!(serde_json::from_value::<DownloadControl>(invalid)
        .unwrap()
        .validate()
        .is_err());
    let mut invalid = valid;
    invalid["enabled"] = json!(["https://example.test/"]);
    assert!(serde_json::from_value::<DownloadControl>(invalid).is_err());
}
