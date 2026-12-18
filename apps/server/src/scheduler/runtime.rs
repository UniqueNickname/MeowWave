use std::{collections::HashMap, future::Future, sync::Arc, time::Duration};

use sqlx::SqlitePool;
use tokio::{
    sync::watch,
    task::{Id, JoinHandle, JoinSet},
    time::{self, Instant, MissedTickBehavior},
};

use crate::{catalog::Catalog, config::ServerConfig};

use super::{clock, maintenance, poll_backups, poll_embeddings, poll_snapshots_at};

pub(super) const POLL: Duration = Duration::from_secs(15);
const DRAIN: Duration = Duration::from_secs(10);

/// The server owns this handle. Dropping it also requests shutdown.
#[must_use]
pub struct Scheduler {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Scheduler {
    pub async fn shutdown(self) {
        let _ = self.stop.send(true);
        if self.task.await.is_err() {
            diagnostic("scheduler_supervisor_failed", "scheduler", "TASK_EXIT");
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Worker {
    Snapshots,
    Backup,
    Embedding,
    Maintenance,
}

impl Worker {
    const SNAPSHOT_WORKERS: [Self; 4] = [
        Self::Snapshots,
        Self::Backup,
        Self::Embedding,
        Self::Maintenance,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Snapshots => "recommendation_snapshots",
            Self::Backup => "backup",
            Self::Embedding => "embedding_dispatch",
            Self::Maintenance => "recommendation_maintenance",
        }
    }

    async fn poll(self, ctx: &Context) -> Result<(), WorkerError> {
        let database = &ctx.database;
        match self {
            Self::Snapshots => {
                poll_snapshots_at(
                    &ctx.snapshot_database,
                    ctx.started_at,
                    |now| async move {
                        if let Some(catalog) = ctx.catalog.as_deref() {
                            if crate::catalog::daily_discovery::prepare(catalog, now)
                                .await
                                .is_err()
                            {
                                diagnostic(
                                    "scheduler_catalog_fallback",
                                    self.name(),
                                    "CATALOG_PREPARE",
                                );
                            }
                        }
                    },
                    clock,
                    ctx.catalog.is_some(),
                )
                .await?;
            }
            Self::Backup => poll_backups(database).await?,
            Self::Embedding => poll_embeddings(database, &ctx.config).await?,
            Self::Maintenance => {
                maintenance::poll(database, clock()?).await?;
                if let Some(catalog) = ctx.catalog.as_deref() {
                    crate::catalog::enrichment::poll(catalog).await;
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum WorkerError {
    #[error("worker could not complete a database operation")]
    Database(#[from] sqlx::Error),
}

impl WorkerError {
    fn code(&self) -> &'static str {
        match self {
            Self::Database(sqlx::Error::PoolTimedOut) => "DB_POOL_TIMEOUT",
            Self::Database(sqlx::Error::PoolClosed) => "DB_POOL_CLOSED",
            Self::Database(_) => "DB_OPERATION",
        }
    }
}

fn diagnostic(event: &str, worker: &str, code: &str) {
    // Do not print provider responses, DB paths, statement values or user IDs.
    eprintln!(
        "{}",
        serde_json::json!({"event": event, "worker": worker, "code": code})
    );
}

struct Context {
    database: SqlitePool,
    snapshot_database: SqlitePool,
    config: ServerConfig,
    catalog: Option<Arc<Catalog>>,
    started_at: i64,
}

pub(super) fn start(
    database: SqlitePool,
    config: ServerConfig,
    catalog: Arc<Catalog>,
) -> Scheduler {
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(run(database, config, Some(catalog), stopped));
    Scheduler { stop, task }
}

pub(super) async fn run_snapshot_jobs(database: SqlitePool, config: ServerConfig) {
    let (_stop, stopped) = watch::channel(false);
    run(database, config, None, stopped).await;
}

async fn run(
    database: SqlitePool,
    config: ServerConfig,
    catalog: Option<Arc<Catalog>>,
    mut stop: watch::Receiver<bool>,
) {
    let Ok(started_at) = clock() else {
        diagnostic("scheduler_start_failed", "scheduler", "INVALID_CLOCK");
        return;
    };
    // A recommendation scan or wait for the optional catalog reader must
    // not borrow the API's only SQLite connection. Both pools use the same
    // WAL database; writer/fence semantics remain owned by SQLite.
    let snapshot_database = if catalog.is_some() {
        snapshot_pool(&database)
    } else {
        database.clone()
    };
    let context = Arc::new(Context {
        database,
        snapshot_database,
        config,
        catalog,
        started_at,
    });
    let mut tasks = JoinSet::new();
    let mut workers = HashMap::new();
    for worker in Worker::SNAPSHOT_WORKERS {
        spawn(&mut tasks, &mut workers, worker, &context, &stop, false);
    }

    // Task panic/restart is isolated to a lane. Delay the restart by one tick
    // to avoid a hot loop. Durable claims abandoned by it age out normally.
    while !*stop.borrow() {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            Some(result) = tasks.join_next_with_id() => {
                let id = match &result {
                    Ok((id, ())) => *id,
                    Err(error) => error.id(),
                };
                if let Some(worker) = workers.remove(&id) {
                    let code = if result.is_err() { "TASK_FAILED" } else { "UNEXPECTED_STOP" };
                    diagnostic("scheduler_worker_restart", worker.name(), code);
                    spawn(&mut tasks, &mut workers, worker, &context, &stop, true);
                }
            }
        }
    }
    drain(&mut tasks).await;
}

pub(super) async fn drain(tasks: &mut JoinSet<()>) {
    if time::timeout(DRAIN, async { while tasks.join_next().await.is_some() {} })
        .await
        .is_err()
    {
        diagnostic("scheduler_drain_timeout", "scheduler", "DRAIN_TIMEOUT");
        tasks.shutdown().await;
    }
}

fn spawn(
    tasks: &mut JoinSet<()>,
    workers: &mut HashMap<Id, Worker>,
    worker: Worker,
    context: &Arc<Context>,
    stop: &watch::Receiver<bool>,
    delayed: bool,
) {
    let (context, stop) = (Arc::clone(context), stop.clone());
    let id = tasks
        .spawn(async move {
            periodic(worker, stop, delayed, || worker.poll(&context)).await;
        })
        .id();
    workers.insert(id, worker);
}

pub(super) async fn periodic<F: Future<Output = Result<(), WorkerError>>>(
    worker: Worker,
    mut stop: watch::Receiver<bool>,
    delayed: bool,
    mut poll: impl FnMut() -> F,
) {
    let first = Instant::now() + if delayed { POLL } else { Duration::ZERO };
    let mut ticks = time::interval_at(first, POLL);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        if *stop.borrow() {
            return;
        }
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = ticks.tick() => {
                if let Err(error) = poll().await {
                    diagnostic("scheduler_cycle_failed", worker.name(), error.code());
                }
            }
        }
    }
}

pub(super) fn snapshot_pool(database: &SqlitePool) -> SqlitePool {
    sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_lazy_with((*database.connect_options()).clone())
}
