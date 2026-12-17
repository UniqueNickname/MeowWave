use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use tauri::WebviewWindow;
use tokio::sync::{mpsc, oneshot, watch, Mutex};
use uuid::Uuid;
use windows::{
    core::{HSTRING, PCWSTR, PWSTR},
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerError, MediaPlayerFailedEventArgs},
    },
    Storage::StorageFile,
    Win32::{
        Foundation::HWND,
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        UI::Controls::Dialogs::{
            CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST,
            OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        },
    },
};

use super::{
    journal::{Journal, Meter, Target},
    Action, AudioError, AudioSnapshot, ListeningContext, PlaybackState,
};
use crate::{auth::AuthClient, library::local_audio::LocalAudioProfile};

const TICKS_PER_MS: u64 = 10_000;

#[derive(Clone, Copy)]
struct PlaybackLaunch {
    generation: u64,
    context: ListeningContext,
}

enum Request {
    Open {
        path: Vec<u16>,
        generation: u64,
        target: Option<Target>,
    },
    OpenExternal {
        audio: Arc<crate::music::PreparedAudio>,
        title: String,
        generation: u64,
        target: Option<Target>,
    },
    OpenManaged {
        path: Vec<u16>,
        title: String,
        generation: u64,
        target: Target,
        autoplay: bool,
    },
    Control(Action),
    Checkpoint,
}

enum Reply {
    Snapshot(Option<AudioSnapshot>),
    Generation(u64),
    LoadedPath(Option<Vec<u16>>),
}

struct Job {
    request: JobRequest,
    reply: oneshot::Sender<Result<Reply, AudioError>>,
}

enum JobRequest {
    Audio(Box<Request>),
    BeginPick,
    LoadedPath,
}

pub(crate) struct AudioService {
    jobs: mpsc::Sender<Job>,
    picker: Mutex<()>,
    playback_generation: watch::Receiver<u64>,
    playback_activity: watch::Receiver<bool>,
    recent_audio: Mutex<recent_audio::RecentAudio>,
}

impl AudioService {
    pub(crate) fn new() -> std::io::Result<Self> {
        let (jobs, mut pending) = mpsc::channel::<Job>(16);
        let (playback_epoch, playback_generation) = watch::channel(0);
        let (playback_status, playback_activity) = watch::channel(false);
        std::thread::Builder::new()
            .name("meowwave-windows-audio".into())
            .spawn(move || {
                // This dedicated thread owns WinRT objects and keeps their apartment alive.
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    return;
                }
                tauri::async_runtime::block_on(async {
                    let mut engine = Engine::new();
                    loop {
                        let job = if engine.meter.is_some()
                            || engine.journal.has_pending()
                            || *playback_status.borrow()
                        {
                            match tokio::time::timeout(Duration::from_millis(200), pending.recv())
                                .await
                            {
                                Ok(job) => job,
                                Err(_) => {
                                    engine.sample();
                                    playback_status.send_if_modified(|busy| {
                                        update_busy(busy, engine.playback_busy())
                                    });
                                    engine.journal.flush().await;
                                    continue;
                                }
                            }
                        } else {
                            pending.recv().await
                        };
                        let Some(Job { request, reply }) = job else {
                            break;
                        };
                        if reply.is_closed() {
                            continue;
                        }
                        engine.sample();
                        let result = match request {
                            JobRequest::Audio(request) => {
                                engine.handle(*request).map(Reply::Snapshot)
                            }
                            JobRequest::BeginPick => Ok(Reply::Generation(engine.generation)),
                            JobRequest::LoadedPath => Ok(Reply::LoadedPath(engine.loaded_path())),
                        };
                        playback_epoch.send_if_modified(|generation| {
                            let changed = *generation != engine.generation;
                            *generation = engine.generation;
                            changed
                        });
                        playback_status
                            .send_if_modified(|busy| update_busy(busy, engine.playback_busy()));
                        engine.journal.flush().await;
                        let _ = reply.send(result);
                    }
                    engine.interrupt();
                    engine.journal.flush().await;
                });
                unsafe { RoUninitialize() };
            })?;
        Ok(Self {
            jobs,
            picker: Mutex::new(()),
            playback_generation,
            playback_activity,
            recent_audio: Mutex::new(recent_audio::RecentAudio::default()),
        })
    }

    async fn call(&self, request: JobRequest) -> Result<Reply, AudioError> {
        let (reply, result) = oneshot::channel();
        self.jobs
            .send(Job { request, reply })
            .await
            .map_err(|_| AudioError::AudioUnavailable)?;
        result.await.map_err(|_| AudioError::AudioUnavailable)?
    }

    async fn request(&self, request: Request) -> Result<Option<AudioSnapshot>, AudioError> {
        match self.call(JobRequest::Audio(Box::new(request))).await? {
            Reply::Snapshot(snapshot) => Ok(snapshot),
            Reply::Generation(_) | Reply::LoadedPath(_) => Err(AudioError::AudioUnavailable),
        }
    }

    pub(super) async fn control(&self, action: Action) -> Result<AudioSnapshot, AudioError> {
        self.request(Request::Control(action))
            .await?
            .ok_or(AudioError::AudioUnavailable)
    }

    pub(crate) async fn end_session(&self) {
        let _ = self.control(Action::Stop { media_from: None }).await;
    }

    pub(crate) async fn checkpoint(&self) {
        let _ = self.request(Request::Checkpoint).await;
    }

    pub(crate) fn playback_activity(&self) -> watch::Receiver<bool> {
        self.playback_activity.clone()
    }

    pub(crate) fn playback_busy(&self) -> bool {
        *self.playback_activity.borrow()
    }

    pub(crate) fn playback_generation(&self) -> watch::Receiver<u64> {
        self.playback_generation.clone()
    }
}

fn update_busy(status: &mut bool, next: bool) -> bool {
    let changed = *status != next;
    *status = next;
    changed
}

pub(super) async fn open(
    window: WebviewWindow,
    service: &AudioService,
    auth: &AuthClient,
    recording_id: Option<Uuid>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let _picker = service
        .picker
        .try_lock()
        .map_err(|_| AudioError::AudioUnavailable)?;
    let Reply::Generation(generation) = service.call(JobRequest::BeginPick).await? else {
        return Err(AudioError::AudioUnavailable);
    };
    let profile = if let Some(recording) = recording_id {
        let mut profile = LocalAudioProfile::open(auth, None).await?;
        if let Some((asset, path)) = profile.verified_managed(recording).await? {
            return service
                .request(Request::OpenManaged {
                    path: path.as_os_str().encode_wide().collect(),
                    title: asset.title,
                    generation,
                    target: Target {
                        path: profile.path.clone(),
                        device: profile.device,
                        recording,
                        source: None,
                        context: ListeningContext::Track,
                    },
                    autoplay: false,
                })
                .await;
        }
        if let Some(path) = profile.linked(recording).await? {
            let target = Target {
                path: profile.path.clone(),
                device: profile.device,
                recording,
                source: None,
                context: ListeningContext::Track,
            };
            match service
                .request(Request::Open {
                    path,
                    generation,
                    target: Some(target),
                })
                .await
            {
                Err(AudioError::FileMissing) => profile.observe(recording, false).await?,
                Ok(Some(snapshot)) if snapshot.error.is_none() => {
                    profile.observe(recording, true).await?;
                    return Ok(Some(snapshot));
                }
                result => return result,
            }
        }
        Some((recording, profile.path.clone()))
    } else {
        None
    };
    let Some(path) = select_file(window).await? else {
        return Ok(None);
    };
    if let Some((recording, expected)) = profile {
        let mut profile = LocalAudioProfile::open(auth, Some(&expected)).await?;
        let snapshot = service
            .request(Request::Open {
                path: path.clone(),
                generation,
                target: Some(Target {
                    path: profile.path.clone(),
                    device: profile.device,
                    recording,
                    source: None,
                    context: ListeningContext::Track,
                }),
            })
            .await?;
        if snapshot.as_ref().is_some_and(|state| state.error.is_none()) {
            profile.remember(recording, &path).await?;
        }
        return Ok(snapshot);
    }
    service
        .request(Request::Open {
            path,
            generation,
            target: None,
        })
        .await
}

pub(super) async fn open_managed(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: Option<u64>,
    context: ListeningContext,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    // Keep local opens serialized with file removal and retention.
    let _picker = service.picker.lock().await;
    if *current.borrow() != generation {
        return Ok(None);
    }
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let (asset, path) = profile
        .verified_managed_for_playback(recording)
        .await?
        .ok_or(AudioError::FileMissing)?;
    service
        .request(Request::OpenManaged {
            path: path.as_os_str().encode_wide().collect(),
            title: asset.title,
            generation,
            target: Target {
                path: profile.path.clone(),
                device: profile.device,
                recording,
                source: None,
                context,
            },
            autoplay: true,
        })
        .await
}

async fn select_file(window: WebviewWindow) -> Result<Option<Vec<u16>>, AudioError> {
    let (reply, result) = oneshot::channel();
    let owner = window.clone();
    window
        .run_on_main_thread(move || {
            let selected = owner
                .hwnd()
                .map_err(|_| AudioError::AudioUnavailable)
                .and_then(pick_file);
            let _ = reply.send(selected);
        })
        .map_err(|_| AudioError::AudioUnavailable)?;
    result.await.map_err(|_| AudioError::AudioUnavailable)?
}

fn pick_file(owner: HWND) -> Result<Option<Vec<u16>>, AudioError> {
    let filter: Vec<u16> = "Audio\0*.wav;*.mp3;*.m4a;*.aac;*.flac;*.ogg;*.opus\0\0"
        .encode_utf16()
        .collect();
    let mut buffer = vec![0_u16; 32_768];
    let mut request = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // Both UTF-16 buffers remain live for the complete synchronous dialog call.
    if !unsafe { GetOpenFileNameW(&mut request) }.as_bool() {
        return if unsafe { CommDlgExtendedError() }.0 == 0 {
            Ok(None)
        } else {
            Err(AudioError::AudioUnavailable)
        };
    }
    let end = buffer
        .iter()
        .position(|&part| part == 0)
        .ok_or(AudioError::FileMissing)?;
    buffer.truncate(end);
    Ok(Some(buffer))
}

#[cfg(test)]
mod tests;

mod catalog_playback;
mod catalog_prefetch;
mod catalog_search;
mod engine;
mod maintenance;
mod preview_audio;
mod provider;
mod recent_audio;
pub(super) use catalog_playback::open_catalog_source;
pub(super) use catalog_prefetch::prefetch_catalog_source;
use engine::Engine;
use provider::open_provider_audio;
pub(super) use provider::{open_external, open_external_preview};
