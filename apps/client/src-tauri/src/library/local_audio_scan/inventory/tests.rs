use super::*;

#[test]
fn another_profile_cannot_reopen_a_review_by_id() {
    let scope = ProfileScope {
        path: "profile-a".into(),
        device: Uuid::new_v4(),
    };
    let id = Uuid::new_v4();
    let job = Arc::new(Job {
        id,
        scope: scope.clone(),
        canceled: AtomicBool::new(false),
        spool: Mutex::new(Spool::new().unwrap()),
    });
    let service = Service {
        current: Mutex::new(Some(Arc::clone(&job))),
        picking: AtomicBool::new(false),
    };
    assert!(service.job(id, &scope).is_ok());
    let different = ProfileScope {
        path: "profile-b".into(),
        device: scope.device,
    };
    assert!(matches!(service.job(id, &different), Err(Error::Missing)));
    assert!(job.canceled.load(Ordering::Acquire));
    assert!(matches!(service.job(id, &scope), Err(Error::Missing)));
}

#[test]
fn only_basenames_and_bounded_pages_leave_the_spool() {
    let mut spool = Spool::new().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let selection = (0..51)
        .map(|i| folder.path().join(format!("absent-{i}.mp3")))
        .collect::<Vec<_>>();
    let end = scan_with_paths(
        &selection,
        || false,
        |path, root, row| spool.write(path, root, row).is_ok(),
    );
    spool.end = Some(end);
    let Response::Page {
        items,
        offset,
        total,
        end,
    } = spool.page(50).unwrap()
    else {
        panic!("page expected");
    };
    assert_eq!(
        (items.len(), offset, total, end),
        (1, 50, 51, Some(ScanEnd::Completed))
    );
    assert_eq!(items[0]["name"], "absent-50.mp3");
    assert!(items[0].get("path").is_none());
    let Response::Page { items, .. } = spool.page(0).unwrap() else {
        panic!("page expected");
    };
    assert_eq!(items.len(), PAGE);
}
