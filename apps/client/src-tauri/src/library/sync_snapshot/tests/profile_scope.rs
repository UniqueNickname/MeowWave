use super::*;

#[test]
fn local_snapshot_path_is_scoped_to_account_and_server() {
    let first = api::server_url("https://music.example/").unwrap();
    let second = api::server_url("https://music.example/another").unwrap();
    let account = Uuid::new_v4();
    let path = profile_path(Path::new("root"), &first, account).unwrap();
    assert_eq!(
        path,
        profile_path(Path::new("root"), &first, account).unwrap()
    );
    assert_ne!(
        path,
        profile_path(Path::new("root"), &second, account).unwrap()
    );
    assert_ne!(
        path,
        profile_path(Path::new("root"), &first, Uuid::new_v4()).unwrap()
    );
}
