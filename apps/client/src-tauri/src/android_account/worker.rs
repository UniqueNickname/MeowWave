//! Native foreground synchronization. WebView polls only sanitized status and
//! can request an early retry; it never schedules network pages or receipts.
use serde_json::json;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::Notify;

use super::{NativeIo, ACCOUNT_GATE};
use crate::android_account_core::{sync::SyncView, AccountCore, AccountError, Result};

#[derive(Default)]
pub(super) struct SyncWorker {
    progress: Mutex<Option<Result<SyncView>>>,
    generation: AtomicU64,
    wake: Notify,
}

enum Outcome {
    Paused,
    Step(Result<SyncView>, u64),
}

impl SyncWorker {
    pub(super) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(super) fn reset(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut progress) = self.progress.lock() {
            *progress = None;
        }
        self.wake();
    }

    pub(super) fn status(&self) -> Result<Option<SyncView>> {
        self.progress
            .lock()
            .map_err(|_| AccountError::UNEXPECTED)?
            .clone()
            .transpose()
    }

    pub(super) fn start(worker: Arc<Self>, io: Arc<Mutex<NativeIo>>) {
        tauri::async_runtime::spawn(async move {
            let mut backoff = 1u64;
            loop {
                let generation = worker.generation.load(Ordering::SeqCst);
                let io = io.clone();
                let outcome = tauri::async_runtime::spawn_blocking(move || {
                    let _transaction = match ACCOUNT_GATE.lock() {
                        Ok(guard) => guard,
                        Err(_) => return Outcome::Step(Err(AccountError::VAULT), 0),
                    };
                    let guard = match io.lock() {
                        Ok(guard) => guard,
                        Err(_) => return Outcome::Step(Err(AccountError::VAULT), 0),
                    };
                    guard.1.store(0, Ordering::Relaxed);
                    match guard.call("accountForeground", json!({})) {
                        Ok(reply)
                            if reply
                                .other
                                .get("foreground")
                                .and_then(serde_json::Value::as_bool)
                                == Some(true) =>
                        {
                            let result = AccountCore(&*guard).sync_step();
                            Outcome::Step(result, guard.1.swap(0, Ordering::Relaxed))
                        }
                        Ok(_) => Outcome::Paused,
                        Err(error) => Outcome::Step(Err(error), 0),
                    }
                })
                .await
                .unwrap_or(Outcome::Step(Err(AccountError::UNEXPECTED), 0));
                let delay = match outcome {
                    Outcome::Paused => Duration::from_secs(30),
                    Outcome::Step(result, retry_after) => {
                        let delay = match &result {
                            Ok(view) if view.is_syncing() => {
                                backoff = 1;
                                Duration::from_millis(100)
                            }
                            Ok(_) => {
                                backoff = 1;
                                Duration::from_secs(30)
                            }
                            Err(AccountError("AUTH_SESSION_EXPIRED" | "AUTH_FORBIDDEN")) => {
                                Duration::from_secs(30)
                            }
                            Err(_) => {
                                let base = backoff;
                                backoff = (backoff * 2).min(60);
                                let jitter = uuid::Uuid::new_v4().as_u128() as u64 % 1000;
                                Duration::from_millis(base * 1000 + jitter)
                            }
                        };
                        if worker.generation.load(Ordering::SeqCst) == generation {
                            if let Ok(mut progress) = worker.progress.lock() {
                                // Recheck inside the lock to prevent stale profile publication.
                                if worker.generation.load(Ordering::SeqCst) == generation {
                                    *progress = Some(result);
                                }
                            }
                        }
                        delay.max(Duration::from_secs(retry_after))
                    }
                };
                tokio::select! {
                    _=tokio::time::sleep(delay)=>{},
                    _=worker.wake.notified()=>{backoff=1;},
                }
            }
        });
    }
}
