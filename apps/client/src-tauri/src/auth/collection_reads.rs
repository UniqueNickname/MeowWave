//! Cooperative cancellation for collection HTTP reads. Never wraps writes or token rotation.
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    sync::Mutex,
};

use tauri::State;
use tokio::sync::watch;
use uuid::Uuid;

use super::{AuthClient, AuthError};

const LIMIT: usize = 32;
const TOMBSTONES: usize = 128;

#[derive(Default)]
pub(crate) struct CollectionReads {
    state: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    active: HashMap<Uuid, watch::Sender<bool>>,
    early: VecDeque<Uuid>,
}

pub(crate) struct ReadTicket<'a> {
    registry: &'a CollectionReads,
    value: Option<(Uuid, watch::Receiver<bool>)>,
}

impl CollectionReads {
    pub(crate) fn start(&self, request: Option<Uuid>) -> Result<ReadTicket<'_>, AuthError> {
        let value = if let Some(id) = request {
            let mut inner = self
                .state
                .lock()
                .map_err(|_| AuthError::ServiceUnavailable)?;
            if inner.early.contains(&id)
                || inner.active.len() >= LIMIT
                || inner.active.contains_key(&id)
            {
                return Err(AuthError::ServiceUnavailable);
            }
            let (signal, receiver) = watch::channel(false);
            inner.active.insert(id, signal);
            Some((id, receiver))
        } else {
            None
        };
        Ok(ReadTicket {
            registry: self,
            value,
        })
    }

    fn cancel(&self, id: Uuid) {
        let Ok(mut inner) = self.state.lock() else {
            return;
        };
        if let Some(signal) = inner.active.get(&id) {
            signal.send_replace(true);
        } else if !inner.early.contains(&id) {
            if inner.early.len() >= TOMBSTONES {
                inner.early.pop_front();
            }
            inner.early.push_back(id);
        }
    }
}

impl ReadTicket<'_> {
    pub(crate) fn check(&self) -> Result<(), AuthError> {
        if self
            .value
            .as_ref()
            .is_some_and(|(_, signal)| *signal.borrow())
        {
            return Err(AuthError::ServiceUnavailable);
        }
        Ok(())
    }

    pub(crate) async fn http<T>(
        &self,
        request: impl Future<Output = Result<T, AuthError>>,
    ) -> Result<T, AuthError> {
        self.check()?;
        if let Some((_, signal)) = &self.value {
            let mut signal = signal.clone();
            tokio::select! {
                biased;
                _ = signal.wait_for(|flag| *flag) => Err(AuthError::ServiceUnavailable),
                result = request => result,
            }
        } else {
            request.await
        }
    }
}

impl Drop for ReadTicket<'_> {
    fn drop(&mut self) {
        if let (Some((id, _)), Ok(mut inner)) = (&self.value, self.registry.state.lock()) {
            inner.active.remove(id);
        }
    }
}

#[tauri::command]
pub(crate) fn collection_cancel_read(state: State<'_, AuthClient>, request_id: Uuid) {
    state.collection_reads.cancel(request_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancels_only_the_matching_read_and_handles_early_cancellation() {
        let registry = CollectionReads::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let ticket = registry.start(Some(first)).unwrap();
        let other = registry.start(Some(second)).unwrap();
        registry.cancel(first);
        assert!(ticket
            .http(std::future::pending::<Result<(), AuthError>>())
            .await
            .is_err());
        assert!(other.http(async { Ok::<_, AuthError>(3) }).await.is_ok());
        let early = Uuid::new_v4();
        registry.cancel(early);
        assert!(registry.start(Some(early)).is_err());
        assert!(registry
            .start(None)
            .unwrap()
            .http(async { Ok::<_, AuthError>(()) })
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn drops_an_already_running_http_future_when_last_client_cancels() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct MarkDrop<'a>(&'a AtomicBool);
        impl Drop for MarkDrop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }

        let registry = CollectionReads::default();
        let id = Uuid::new_v4();
        let ticket = registry.start(Some(id)).unwrap();
        let began = tokio::sync::Notify::new();
        let dropped = AtomicBool::new(false);
        let cancel = async {
            began.notified().await;
            registry.cancel(id);
        };
        let work = ticket.http(async {
            let _guard = MarkDrop(&dropped);
            began.notify_one();
            std::future::pending::<Result<(), AuthError>>().await
        });
        let (result, ()) = tokio::join!(work, cancel);
        assert!(result.is_err());
        assert!(dropped.load(Ordering::Relaxed));
    }
}
