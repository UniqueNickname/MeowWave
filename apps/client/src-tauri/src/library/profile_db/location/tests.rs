use super::*;

fn fixture_directory(root: &Path, id: Uuid, base: Option<&Path>) -> PathBuf {
    let directory = directory_path(root, id, base);
    fs::create_dir_all(&directory).unwrap();
    // Marker-resolution tests need an existing nonempty file only. The
    // relocation tests separately exercise actual SQLite integrity.
    fs::write(directory.join("sync.sqlite"), b"profile fixture").unwrap();
    directory
}

#[tokio::test]
async fn moved_profile_cannot_be_recreated_if_its_database_disappears() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let old = fixture_directory(root.path(), id, None);
    let active = fixture_directory(root.path(), id, Some(external.path()));
    let location = Location::new(id, Some(external.path().to_owned()), Uuid::new_v4());
    write_marker(&active, &location).unwrap();
    write_json(&pointer_path(root.path(), id), &location).unwrap();
    let database = resolve(root.path(), id).unwrap();
    assert_eq!(database, active.join("sync.sqlite"));
    assert!(requires_existing(&database).unwrap());

    fs::remove_file(&database).unwrap();
    assert!(resolve(root.path(), id).is_err());
    assert!(requires_existing(&database).is_err());
    assert!(crate::library::profile_db::open_database(&database)
        .await
        .is_err());
    assert!(!database.exists());
    assert_eq!(
        fs::read(old.join("sync.sqlite")).unwrap(),
        b"profile fixture"
    );
}

#[test]
fn corrupt_pointer_never_falls_back_to_old_default_and_does_not_hide_other_profiles() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let [moved, other, corrupt] = std::array::from_fn(|_| Uuid::new_v4());
    let _old = fixture_directory(root.path(), moved, None);
    let unaffected = fixture_directory(root.path(), other, None);
    let corrupt_old = fixture_directory(root.path(), corrupt, None);
    let active = fixture_directory(root.path(), moved, Some(external.path()));
    let location = Location::new(moved, Some(external.path().to_owned()), Uuid::new_v4());
    write_marker(&active, &location).unwrap();
    write_json(&pointer_path(root.path(), moved), &location).unwrap();
    fs::write(pointer_path(root.path(), corrupt), b"{invalid").unwrap();
    assert!(resolve(root.path(), corrupt).is_err());
    assert_eq!(
        resolve(root.path(), other).unwrap(),
        unaffected.join("sync.sqlite")
    );
    let actual = profile_directories(root.path())
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    let expected: std::collections::BTreeSet<_> = [active, unaffected].into_iter().collect();
    assert_eq!(actual, expected);
    assert!(corrupt_old.join("sync.sqlite").is_file());
}

#[test]
fn return_to_default_still_requires_matching_verified_marker() {
    let root = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let default = fixture_directory(root.path(), id, None);
    let location = Location::new(id, None, Uuid::new_v4());
    write_marker(&default, &location).unwrap();
    write_json(&pointer_path(root.path(), id), &location).unwrap();
    assert_eq!(
        resolve(root.path(), id).unwrap(),
        default.join("sync.sqlite")
    );
    let unrelated = Location::new(id, None, Uuid::new_v4());
    write_marker(&default, &unrelated).unwrap();
    assert!(resolve(root.path(), id).is_err());
    assert!(requires_existing(&default.join("sync.sqlite")).is_err());
}
