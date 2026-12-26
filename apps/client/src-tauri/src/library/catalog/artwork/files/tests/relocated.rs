use super::*;
use crate::library::profile_db::location::{
    directory_path, pointer_path, write_json, write_marker, Location,
};

#[test]
fn maintenance_prunes_only_the_current_relocated_profile_cache() {
    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let location = Location::new(id, Some(external.path().to_owned()), Uuid::new_v4());
    let active = directory_path(root.path(), id, location.base.as_deref());
    let old = directory_path(root.path(), id, None);
    for dir in [&active, &old] {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("sync.sqlite"), b"fixture database marker").unwrap();
        let profile = dir.join("sync.sqlite");
        assert!(cache_write(&profile, "old", b"\xff\xd8\xfftest"));
        set_modified(
            &cached_file(&profile, "old"),
            SystemTime::now() - CACHE_TTL - Duration::from_secs(3600),
        );
    }
    write_marker(&active, &location).unwrap();
    write_json(&pointer_path(root.path(), id), &location).unwrap();
    maintain(root.path(), || false);
    assert!(!cached_file(&active.join("sync.sqlite"), "old").exists());
    assert!(cached_file(&old.join("sync.sqlite"), "old").exists());
    assert!(active.join("sync.sqlite").is_file());
}
