//! Workers live with the app, not a webview or a detached setup loop.
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Mutex,
};

use tauri::{AppHandle, Manager};
use tokio::sync::watch;

#[cfg(windows)]
mod profile;
#[cfg(windows)]
mod schedule;

type Task = tauri::async_runtime::JoinHandle<()>;

pub(crate) struct Background {
    stop: watch::Sender<bool>,
    tasks: Mutex<Vec<Task>>,
    exit: AtomicU8,
}

impl Background {
    pub(crate) fn start(app: &AppHandle, root: std::path::PathBuf) -> Self {
        let (stop, exit) = watch::channel(false);
        let mut tasks = vec![tauri::async_runtime::spawn(artwork(root, exit))];
        tasks.push(tauri::async_runtime::spawn(
            crate::background_artwork::synchronize(app.clone(), stop.subscribe()),
        ));
        #[cfg(windows)]
        tasks.push(tauri::async_runtime::spawn(
            crate::background_artwork::generate(app.clone(), stop.subscribe()),
        ));
        #[cfg(windows)]
        for lane in crate::profile_work::wake::Lane::ALL {
            tasks.push(tauri::async_runtime::spawn(profile::run(
                app.clone(),
                lane,
                stop.subscribe(),
            )));
        }
        #[cfg(not(windows))]
        let _ = app;
        Self {
            stop,
            tasks: Mutex::new(tasks),
            exit: AtomicU8::new(0),
        }
    }

    pub(crate) fn exiting(&self) -> bool {
        self.exit.load(Ordering::Acquire) == 2
    }

    pub(crate) fn request_exit(&self, app: AppHandle, code: i32) {
        if self
            .exit
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.stop.send_replace(true);
        let mut tasks = std::mem::take(&mut *self.tasks.lock().unwrap_or_else(|e| e.into_inner()));
        tauri::async_runtime::spawn(async move {
            if tokio::time::timeout(std::time::Duration::from_secs(3), async {
                let workers = async {
                    for task in &mut tasks {
                        let _ = task.await;
                    }
                };
                #[cfg(windows)]
                tokio::join!(workers, async {
                    if let Some(audio) = app.try_state::<crate::audio::AudioService>() {
                        audio.end_session().await;
                    }
                });
                #[cfg(not(windows))]
                workers.await;
            })
            .await
            .is_err()
            {
                for task in tasks {
                    task.abort();
                }
            }
            if let Some(background) = app.try_state::<Self>() {
                background.exit.store(2, Ordering::Release);
            }
            app.exit(code);
        });
    }

    pub(crate) fn stop(&self) {
        self.stop.send_replace(true);
        for task in self
            .tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
        {
            task.abort();
        }
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn artwork(root: std::path::PathBuf, mut stop: watch::Receiver<bool>) {
    use crate::library::catalog::artwork::files::{maintain, CLEANUP_INTERVAL};
    let mut ticks = tokio::time::interval(CLEANUP_INTERVAL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = stop.changed() => break,
            _ = ticks.tick() => {
                let root = root.clone();
                let stop = stop.clone();
                let _ = tauri::async_runtime::spawn_blocking(move ||
                    maintain(&root, || *stop.borrow())).await;
            }
        }
    }
}
