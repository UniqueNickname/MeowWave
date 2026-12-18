use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use tokio::sync::{watch, Notify};

use crate::scheduler::runtime::{periodic, Worker, WorkerError, POLL};

#[tokio::test(start_paused = true)]
async fn stalled_worker_does_not_delay_other_workers_or_overlap_itself() {
    let (stop, receiver) = watch::channel(false);
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let backup_calls = Arc::new(AtomicUsize::new(0));
    let slow = tokio::spawn({
        let (entered, release, backup_calls) =
            (entered.clone(), release.clone(), backup_calls.clone());
        let receiver = receiver.clone();
        async move {
            periodic(Worker::Backup, receiver, false, || async {
                backup_calls.fetch_add(1, Ordering::SeqCst);
                entered.notify_one();
                release.notified().await;
                Ok(())
            })
            .await;
        }
    });
    entered.notified().await;

    let completed = Arc::new(Notify::new());
    let healthy_calls = Arc::new(AtomicUsize::new(0));
    let healthy = tokio::spawn({
        let (completed, healthy_calls) = (completed.clone(), healthy_calls.clone());
        async move {
            periodic(Worker::Embedding, receiver, false, || async {
                let attempt = healthy_calls.fetch_add(1, Ordering::SeqCst);
                completed.notify_one();
                if attempt == 0 {
                    Err(WorkerError::Database(sqlx::Error::PoolTimedOut))
                } else {
                    Ok(())
                }
            })
            .await;
        }
    });
    completed.notified().await;
    tokio::time::advance(POLL).await;
    completed.notified().await;
    assert_eq!(healthy_calls.load(Ordering::SeqCst), 2);
    assert_eq!(backup_calls.load(Ordering::SeqCst), 1);

    stop.send(true).unwrap();
    healthy.await.unwrap();
    assert!(
        !slow.is_finished(),
        "an in-flight cycle can finish during shutdown"
    );
    release.notify_one();
    slow.await.unwrap();
    assert_eq!(backup_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn shutdown_cancels_and_joins_a_worker_that_does_not_drain() {
    use tokio::task::JoinSet;

    struct OnDrop(Arc<AtomicUsize>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let mut tasks = JoinSet::new();
    let dropped = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Notify::new());
    tasks.spawn({
        let (dropped, started) = (dropped.clone(), started.clone());
        async move {
            let _running = OnDrop(dropped);
            started.notify_one();
            std::future::pending::<()>().await;
        }
    });
    started.notified().await;
    crate::scheduler::runtime::drain(&mut tasks).await;
    assert!(tasks.is_empty());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn stalled_recommendation_reader_does_not_consume_api_connection() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("isolated.sqlite"))
        .await
        .unwrap();
    let snapshots = crate::scheduler::runtime::snapshot_pool(&db);
    let mut worker = snapshots.begin().await.unwrap();
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&mut *worker)
        .await
        .unwrap();
    assert_eq!(before, 0);
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        super::fixtures::add_user(&db, "listener").await;
        let after: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(after, 1);
    })
    .await
    .unwrap();
    let still_pinned: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&mut *worker)
        .await
        .unwrap();
    assert_eq!(still_pinned, 0);
}
