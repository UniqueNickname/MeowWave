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
use crate::auth::{
    catalog::external::load_playback_sources, local_audio::LocalAudioProfile, AuthClient,
};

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
        audio: crate::music::PreparedAudio,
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
}

impl AudioService {
    pub(crate) fn new() -> std::io::Result<Self> {
        let (jobs, mut pending) = mpsc::channel::<Job>(16);
        let (playback_epoch, playback_generation) = watch::channel(0);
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
                        let job = if engine.meter.is_some() || engine.journal.has_pending() {
                            match tokio::time::timeout(Duration::from_millis(200), pending.recv())
                                .await
                            {
                                Ok(job) => job,
                                Err(_) => {
                                    engine.sample();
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

    pub(crate) async fn checkpoint(&self) {
        let _ = self.request(Request::Checkpoint).await;
    }

    pub(crate) fn playback_generation(&self) -> watch::Receiver<u64> {
        self.playback_generation.clone()
    }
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
        .verified_managed(recording)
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

pub(super) async fn open_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
    generation: Option<u64>,
    search_app: Option<&tauri::AppHandle>,
    context: ListeningContext,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let mut current = service.playback_generation();
    let generation = generation.unwrap_or(*current.borrow());
    let play = async {
        match open_managed(service, auth, recording, Some(generation), context).await {
            Err(AudioError::FileMissing) => {}
            result => return result,
        }
        if let Some(shared) =
            crate::auth::catalog::storage::fetch(auth, recording, |_| true).await?
        {
            let _lease = crate::auth::catalog::external::hold_profile_scope(auth, &shared.scope)
                .await
                .map_err(|_| AudioError::AudioProfileUnavailable)?;
            let result = service
                .request(Request::OpenExternal {
                    audio: shared.audio,
                    title: shared.title,
                    generation,
                    target: Some(Target {
                        path: shared.scope.path.clone(),
                        device: shared.scope.device,
                        recording: shared.recording,
                        source: None,
                        context,
                    }),
                })
                .await;
            if matches!(&result, Ok(None))
                || result.as_ref().is_ok_and(|snapshot| {
                    snapshot
                        .as_ref()
                        .is_some_and(|snapshot| snapshot.error.is_none())
                })
            {
                return result;
            }
        }
        let (sources, search) = load_playback_sources(auth, recording)
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?;
        let mut last_error = AudioError::ExternalSourceMissing;
        for resolved in sources {
            let provider = resolved.source.provider;
            let key = resolved.source.external_key.clone();
            let title = resolved.title.clone();
            let scope = resolved.scope.clone();
            let result = open_provider_audio(
                service,
                auth,
                resolved.source,
                resolved.title,
                resolved.scope,
                Some(resolved.recording),
                PlaybackLaunch {
                    generation,
                    context,
                },
            )
            .await;
            match result {
                Ok(Some(snapshot)) if snapshot.error.is_none() => {
                    let _ = crate::auth::catalog::observations::enqueue(
                        auth,
                        &scope,
                        provider,
                        &key,
                        &title,
                        snapshot.duration_ms,
                    )
                    .await;
                    return Ok(Some(snapshot));
                }
                Ok(Some(snapshot)) => {
                    last_error = snapshot
                        .error
                        .unwrap_or(AudioError::ExternalAudioUnavailable);
                }
                Ok(None) => return Ok(None),
                Err(
                    error @ (AudioError::ExternalAudioUnavailable
                    | AudioError::ExternalProviderUnavailable
                    | AudioError::AudioFormatUnsupported
                    | AudioError::AudioPlaybackFailed),
                ) => last_error = error,
                Err(error) => return Err(error),
            }
        }
        if let Some((app, target)) = search_app.zip(search) {
            return catalog_search::open_discovered(
                app,
                service,
                auth,
                target,
                PlaybackLaunch {
                    generation,
                    context,
                },
                last_error,
            )
            .await;
        }
        Err(last_error)
    };
    tokio::select! {
        biased;
        _ = current.wait_for(|epoch| *epoch != generation) => Ok(None),
        result = play => result,
    }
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

mod catalog_search;
mod engine;
mod maintenance;
mod provider;
use engine::Engine;
pub(super) use provider::open_external;
use provider::open_provider_audio;
