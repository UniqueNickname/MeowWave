//! Mocked frontend invokes do not exercise Tauri ACLs. Check the three
//! independently maintained command registries as part of the native tests.
use std::collections::BTreeSet;

#[test]
fn registered_commands_have_explicit_main_window_permissions() {
    let source = include_str!("lib.rs");
    let handlers = source
        .split_once(".invoke_handler(tauri::generate_handler![")
        .unwrap()
        .1
        .split_once("])")
        .unwrap()
        .0;
    let handlers: Vec<_> = handlers
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.rsplit("::").next().unwrap().to_owned())
        .collect();
    let expected: BTreeSet<_> = handlers.iter().cloned().collect();
    assert_eq!(handlers.len(), expected.len(), "duplicate invoke handler");

    let manifest = include_str!("../build.rs");
    let manifest = manifest
        .split_once(".commands(&[")
        .unwrap()
        .1
        .split_once("])")
        .unwrap()
        .0;
    let manifest: BTreeSet<_> = manifest
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.trim_matches('"').to_owned())
        .collect();
    let android = android_handlers();
    assert_eq!(
        manifest,
        expected.union(&android).cloned().collect(),
        "app manifest differs from platform invoke handlers"
    );

    let capability: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/main-runtime.json")).unwrap();
    let permissions: BTreeSet<_> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| {
            let permission = item.as_str().unwrap();
            match permission {
                "core:event:allow-listen" | "core:event:allow-unlisten" => None,
                _ => Some(permission.strip_prefix("allow-").unwrap().replace('-', "_")),
            }
        })
        .collect();
    assert_eq!(
        permissions, expected,
        "main window capabilities differ from invoke handlers"
    );
}

#[test]
fn windows_chrome_permissions_are_limited_to_main_window() {
    let capability: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/windows-chrome.json")).unwrap();
    assert_eq!(capability["platforms"], serde_json::json!(["windows"]));
    assert_eq!(capability["windows"], serde_json::json!(["main"]));
    let permissions: BTreeSet<_> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap())
        .collect();
    assert_eq!(
        permissions,
        BTreeSet::from([
            "core:window:allow-is-decorated",
            "core:window:allow-is-maximized",
            "core:window:allow-minimize",
            "core:window:allow-toggle-maximize",
            "core:window:allow-close",
            "core:window:allow-start-dragging",
            "core:window:allow-internal-toggle-maximize",
        ])
    );
    let shared: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let windows: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.windows.conf.json")).unwrap();
    let mut expected = shared["app"]["windows"].clone();
    expected[0]["decorations"] = serde_json::json!(false);
    assert_eq!(windows["app"]["windows"], expected);
    assert_eq!(
        shared["app"]["security"]["capabilities"],
        serde_json::json!(["main-runtime"])
    );
    assert_eq!(
        windows["app"]["security"]["capabilities"],
        serde_json::json!(["main-runtime", "windows-chrome"])
    );
}

#[test]
fn android_capability_cannot_call_desktop_commands() {
    let capability: serde_json::Value =
        serde_json::from_str(include_str!("../capabilities/android-runtime.json")).unwrap();
    assert_eq!(capability["platforms"], serde_json::json!(["android"]));
    assert_eq!(capability["windows"], serde_json::json!(["main"]));
    let permissions: BTreeSet<_> = capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|permission| {
            permission
                .as_str()
                .unwrap()
                .strip_prefix("allow-")
                .unwrap()
                .replace('-', "_")
        })
        .collect();
    let handlers = android_handlers();
    assert_eq!(permissions, handlers);
    assert!(handlers.iter().all(|command| command == "native_runtime"
        || command.starts_with("android_auth_")
        || matches!(
            command.as_str(),
            "android_sync_status"
                | "android_sync_wake"
                | "android_sync_set_like"
                | "android_sync_like_state"
                | "android_sync_collection_state"
                | "android_sync_set_collection"
                | "android_sync_playlist_mutate"
                | "android_sync_playlist_read"
                | "android_sync_playlist_list"
                | "android_sync_conflicts"
                | "android_sync_discard_conflict"
                | "android_sync_retry_conflict"
                | "android_sync_recording"
                | "android_sync_catalog_page"
                | "android_browse"
                | "android_personal"
                | "android_sync_collection_page"
                | "android_playback_snapshot"
                | "android_playback_queue"
                | "android_playback_control"
                | "android_download_control"
                | "android_lyrics_control"
                | "android_background_read"
        )));
    let android: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.android.conf.json")).unwrap();
    assert_eq!(
        android["app"]["security"]["capabilities"],
        serde_json::json!(["android-runtime"])
    );
    assert_eq!(android["bundle"]["android"]["minSdkVersion"], 29);
    // Kotlin transport and vault have no raw plugin permissions in the WebView ACL.
    assert!(!capability["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry.as_str().unwrap().contains(':')));
}

fn android_handlers() -> BTreeSet<String> {
    let source = include_str!("android.rs");
    let handlers = source
        .split_once(".invoke_handler(tauri::generate_handler![")
        .unwrap()
        .1
        .split_once("])")
        .unwrap()
        .0;
    let handlers: Vec<_> = handlers
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.rsplit("::").next().unwrap().to_owned())
        .collect();
    let set: BTreeSet<_> = handlers.iter().cloned().collect();
    assert_eq!(handlers.len(), set.len());
    set
}
