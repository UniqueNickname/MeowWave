use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Notify;

fn policy(revision: i64) -> Policy {
    Policy {
        revision,
        auto_fill_enabled: false,
        disk_budget_bytes: 1024,
        max_concurrent_jobs: 1,
        source_policy: None,
        cache_policy: None,
    }
}

#[tokio::test]
async fn disconnect_and_new_policy_invalidate_old_work_even_after_fast_reconnect() {
    let session = Session::default();
    assert!(session.current().is_none());
    session.update(Some(policy(1)));
    let first = session.current().unwrap();
    session.update(Some(policy(1)));
    assert!(Arc::ptr_eq(&first, &session.current().unwrap()));
    session.update(None);
    session.update(Some(policy(1)));
    session.stale(&first).await;
    let second = session.current().unwrap();
    session.update(Some(policy(2)));
    session.stale(&second).await;
    assert_eq!(session.current().unwrap().revision, 2);
    session.update(None);
    assert!(session.current().is_none());
}

#[tokio::test(start_paused = true)]
async fn slow_worker_does_not_throttle_paced_heartbeat_and_is_cancelled_on_revocation() {
    let session = Arc::new(Session::default());
    let started = Arc::new(Notify::new());
    let heartbeats = AtomicUsize::new(0);
    let worker = tokio::spawn({
        let (session, started) = (session.clone(), started.clone());
        async move {
            let policy = WorkClock::new().next(&session).await;
            session
                .guard(&policy, async {
                    started.notify_one();
                    std::future::pending::<()>().await;
                })
                .await
        }
    });
    let control = heartbeat_loop(&session, async || {
        let beats = heartbeats.fetch_add(1, Ordering::SeqCst);
        if beats == 3 {
            Ok(None)
        } else {
            Ok(Some(policy(1)))
        }
    });
    tokio::pin!(control);
    tokio::select! {
        () = started.notified() => {}
        _ = &mut control => panic!("revoked before the first worker pass"),
    }
    assert!(control.await.is_err());
    assert_eq!(heartbeats.load(Ordering::SeqCst), 4);
    assert!(session.current().is_none());
    assert_eq!(worker.await.unwrap(), None);
}

#[tokio::test(start_paused = true)]
async fn transient_disconnect_cancels_media_inventory_and_lyrics_before_reconnect() {
    use std::cell::RefCell;

    let session = Session::default();
    session.update(Some(policy(1)));
    let old = session.current().unwrap();
    let never_publish = || async {
        time::sleep(Duration::from_secs(120)).await;
        panic!("stale work reached publication");
    };
    let began = time::Instant::now();
    let observations = RefCell::new(Vec::new());
    let connect = heartbeat_loop(&session, async || {
        let at = began.elapsed().as_secs();
        let attempt = observations.borrow().len();
        observations.borrow_mut().push(at);
        match attempt {
            0 | 1 => Err("simulated network failure".into()),
            2 => Ok(Some(policy(1))),
            3 => Err("simulated network failure".into()),
            _ => Ok(None),
        }
    });

    let (media, inventory, lyrics, result) = tokio::join!(
        session.guard(&old, never_publish()),
        session.guard(&old, never_publish()),
        session.guard(&old, never_publish()),
        connect,
    );
    assert!(media.is_none() && inventory.is_none() && lyrics.is_none());
    assert!(result.is_err());
    assert_eq!(observations.into_inner(), [0, 1, 3, 18, 19]);
    assert!(session.current().is_none());
}

#[tokio::test]
async fn old_lease_is_never_polled_after_reconnect_even_if_work_is_ready() {
    let session = Session::default();
    session.update(Some(policy(1)));
    let stale = session.current().unwrap();
    session.update(None);
    session.update(Some(policy(1)));

    let calls = AtomicUsize::new(0);
    let write = || async { calls.fetch_add(1, Ordering::SeqCst) };
    assert_eq!(session.guard(&stale, write()).await, None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        session.guard(&session.current().unwrap(), write()).await,
        Some(0)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
