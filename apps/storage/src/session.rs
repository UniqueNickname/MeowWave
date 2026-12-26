//! A single heartbeat owns policy/online state. Work is scoped to one
//! continuous authorized session, even when a reconnect has the same policy.
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use meowwave_native_music::{
    lyrics::service::LyricsService,
    provider_registry::central::{SourceId, SourceOperation},
};
use reqwest::Client;
use tokio::{
    sync::{watch, Semaphore},
    task::JoinSet,
    time::{self, MissedTickBehavior},
};

use crate::{
    connection::{client, Credentials, Policy},
    deletion::Deletion,
    inventory::Inventory,
    Result, Storage,
};

const PERIOD: Duration = Duration::from_secs(15);
const RETRY_MAX: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Session {
    current: watch::Sender<Option<Arc<Policy>>>,
    reconciled: AtomicBool,
}

impl Session {
    pub(super) fn current(&self) -> Option<Arc<Policy>> {
        self.current.borrow().clone()
    }

    pub(super) fn writes_ready(&self) -> bool {
        self.reconciled.load(Ordering::Acquire)
    }

    fn update(&self, next: Option<Policy>) {
        self.current.send_if_modified(move |active| {
            if active.as_deref() == next.as_ref() {
                return false;
            }
            *active = next.map(Arc::new);
            true
        });
    }

    async fn stale(&self, policy: &Arc<Policy>) {
        let mut listener = self.current.subscribe();
        let _ = listener
            .wait_for(|current| !current.as_ref().is_some_and(|p| Arc::ptr_eq(p, policy)))
            .await;
    }

    pub(super) async fn guard<T>(
        &self,
        policy: &Arc<Policy>,
        work: impl Future<Output = T>,
    ) -> Option<T> {
        tokio::select! {
            biased;
            () = self.stale(policy) => None,
            result = work => Some(result),
        }
    }
}

struct ClearSession<'a>(&'a Session);

impl Drop for ClearSession<'_> {
    fn drop(&mut self) {
        self.0.update(None);
    }
}

impl Storage {
    pub async fn run_heartbeat(self) -> Result<()> {
        let credentials = Arc::new(self.read_credentials()?);
        let http = client()?;
        let storage = Arc::new(self);
        let result = storage
            .clone()
            .run_session(Arc::new(Session::default()), credentials, http)
            .await;
        storage.database.close().await;
        result
    }

    pub async fn run_download_worker(self) -> Result<()> {
        let credentials = Arc::new(self.read_credentials()?);
        let http = client()?;
        let storage = Arc::new(self);
        let session = Arc::new(Session::default());
        let active = ClearSession(&session);
        let capabilities = storage.capabilities().await;
        let slots = Arc::new(Semaphore::new(16));
        let mut workers = JoinSet::new();
        for lane in 0..16 {
            workers.spawn(download_lane(
                storage.clone(),
                session.clone(),
                credentials.clone(),
                http.clone(),
                slots.clone(),
                lane,
            ));
        }
        let result = tokio::select! {
            result = heartbeat_loop(&session, || storage.heartbeat(&http, &credentials, &capabilities)) => result,
            signal = shutdown_signal() => signal,
            _ = workers.join_next() => Err("Download Worker stopped unexpectedly".into()),
        };
        drop(active);
        workers.shutdown().await;
        storage.database.close().await;
        result
    }

    pub(super) async fn run_session(
        self: Arc<Self>,
        session: Arc<Session>,
        credentials: Arc<Credentials>,
        http: Client,
    ) -> Result<()> {
        let active = ClearSession(&session);
        let capabilities = self.capabilities().await;
        let mut workers = JoinSet::new();
        workers.spawn(media_worker(
            self.clone(),
            session.clone(),
            credentials.clone(),
            http.clone(),
        ));
        workers.spawn(lyrics_worker(
            self.clone(),
            session.clone(),
            credentials.clone(),
            http.clone(),
        ));
        let result = tokio::select! {
            result = heartbeat_loop(&session, || self.heartbeat(&http, &credentials, &capabilities)) => result,
            signal = shutdown_signal() => signal,
            _ = workers.join_next() => Err("Storage worker stopped unexpectedly".into()),
        };
        drop(active);
        workers.shutdown().await;
        result
    }
}

async fn shutdown_signal() -> Result<()> {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        return tokio::select! {
            signal = tokio::signal::ctrl_c() => Ok(signal?),
            _ = terminate.recv() => Ok(()),
        };
    }
    Ok(tokio::signal::ctrl_c().await?)
}

async fn heartbeat_loop(
    session: &Session,
    mut heartbeat: impl AsyncFnMut() -> Result<Option<Policy>>,
) -> Result<()> {
    let mut delay = Duration::from_secs(1);
    loop {
        let wait = match heartbeat().await {
            Ok(Some(policy)) => {
                let previous = session.current();
                if previous.as_deref() != Some(&policy) {
                    println!("Storage auto-fill policy: {}", policy.auto_fill_enabled);
                }
                if previous.is_none() {
                    println!("Storage node connected");
                }
                session.update(Some(policy));
                delay = Duration::from_secs(1);
                PERIOD
            }
            Ok(None) => {
                session.update(None);
                return Err("Storage credential rejected; pair again".into());
            }
            Err(_) => {
                if session.current().is_some() {
                    eprintln!("Storage node disconnected; reconnecting");
                }
                session.update(None);
                let wait = delay;
                delay = (delay * 2).min(RETRY_MAX);
                wait
            }
        };
        time::sleep(wait).await;
    }
}

struct WorkClock(time::Interval);

impl WorkClock {
    fn new() -> Self {
        let mut ticks = time::interval(PERIOD);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Self(ticks)
    }

    async fn next(&mut self, session: &Session) -> Arc<Policy> {
        loop {
            self.0.tick().await;
            if let Some(policy) = session.current() {
                return policy;
            }
            // Start promptly on the first valid heartbeat or after reconnect.
            let mut listener = session.current.subscribe();
            let active = listener
                .wait_for(Option::is_some)
                .await
                .ok()
                .and_then(|p| p.clone());
            if let Some(policy) = active {
                self.0.reset();
                return policy;
            }
        }
    }
}

async fn download_lane(
    storage: Arc<Storage>,
    session: Arc<Session>,
    credentials: Arc<Credentials>,
    http: Client,
    slots: Arc<Semaphore>,
    lane: u32,
) {
    let mut ticks = WorkClock::new();
    loop {
        let policy = ticks.next(&session).await;
        if lane >= policy.max_concurrent_jobs {
            continue;
        }
        session
            .guard(&policy, async {
                let Ok(writer) = slots.clone().try_acquire_owned() else {
                    return;
                };
                let writer = Arc::new(writer);
                if storage
                    .download_once(&http, &credentials, &policy, &writer)
                    .await
                    .is_err()
                {
                    eprintln!("Download Worker temporarily unavailable");
                }
            })
            .await;
    }
}

async fn media_worker(
    storage: Arc<Storage>,
    session: Arc<Session>,
    credentials: Arc<Credentials>,
    http: Client,
) {
    let (mut inventory, mut deletion, mut cursor) = (Inventory::default(), Deletion::default(), 0);
    let mut ticks = WorkClock::new();
    let mut local_after = None;
    loop {
        let policy = ticks.next(&session).await;
        session
            .guard(&policy, async {
                let Ok(writer) = storage.write_slot.clone().try_acquire_owned() else {
                    return;
                };
                let writer = Arc::new(writer);
                if !session.writes_ready() {
                    if storage.reconcile_from(&mut local_after).await.is_err() {
                        eprintln!("Storage local reconciliation temporarily unavailable");
                        return;
                    }
                    session.reconciled.store(true, Ordering::Release);
                }
                // Keep cursor and deletion ACK across retries and reconnects.
                if deletion.step(&storage, &http, &credentials).await.is_err() {
                    eprintln!("Storage deletion temporarily unavailable");
                }
                if inventory.step(&storage, &http, &credentials).await.is_err() {
                    eprintln!("Storage inventory temporarily unavailable");
                }
                if storage
                    .work_once(&http, &credentials, &policy, &mut cursor, &writer)
                    .await
                    .is_err()
                {
                    eprintln!("Storage worker temporarily unavailable");
                }
            })
            .await;
    }
}

async fn lyrics_worker(
    storage: Arc<Storage>,
    session: Arc<Session>,
    credentials: Arc<Credentials>,
    http: Client,
) {
    let Ok(service) = LyricsService::new() else {
        std::future::pending::<()>().await;
        return;
    };
    let mut ticks = WorkClock::new();
    loop {
        let policy = ticks.next(&session).await;
        if !session.writes_ready() {
            continue;
        }
        session
            .guard(&policy, async {
                if storage
                    .lyrics_step(
                        &http,
                        &credentials,
                        &service,
                        policy
                            .source_policy
                            .as_ref()
                            .is_some_and(|s| s.allows(SourceOperation::Lyrics, SourceId::Lrclib)),
                    )
                    .await
                    .is_err()
                {
                    eprintln!("Storage lyrics temporarily unavailable");
                }
            })
            .await;
    }
}

#[cfg(test)]
mod tests;
