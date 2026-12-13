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
    assert_eq!(
        manifest, expected,
        "app manifest differs from invoke handlers"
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
