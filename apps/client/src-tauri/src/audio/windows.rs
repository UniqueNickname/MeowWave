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
use tokio::sync::{mpsc, oneshot, Mutex};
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
    Action, AudioError, AudioSnapshot, PlaybackState,
};
use crate::auth::{
    catalog::external::{
        hold_profile_scope, profile_scope, resolve_source, ProfileScope, SourceInput,
    },
    local_audio::LocalAudioProfile,
    AuthClient,
};

const TICKS_PER_MS: u64 = 10_000;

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
    Audio(Request),
    BeginPick,
    LoadedPath,
}

pub(crate) struct AudioService {
    jobs: mpsc::Sender<Job>,
    picker: Mutex<()>,
}

impl AudioService {
    pub(crate) fn new() -> std::io::Result<Self> {
        let (jobs, mut pending) = mpsc::channel::<Job>(16);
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
                                engine.handle(request).map(Reply::Snapshot)
                            }
                            JobRequest::BeginPick => Ok(Reply::Generation(engine.generation)),
                            JobRequest::LoadedPath => Ok(Reply::LoadedPath(engine.loaded_path())),
                        };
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
        match self.call(JobRequest::Audio(request)).await? {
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

pub(super) async fn open_external(
    service: &AudioService,
    auth: &AuthClient,
    provider: crate::music::MusicProvider,
    external_id: String,
    title: String,
) -> Result<Option<AudioSnapshot>, AudioError> {
    if title.trim().is_empty() || title.chars().count() > 300 || title.chars().any(char::is_control)
    {
        return Err(AudioError::ExternalAudioUnavailable);
    }
    let scope = profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let result = open_provider_audio(
        service,
        auth,
        SourceInput {
            provider,
            external_key: external_id.clone(),
        },
        title.clone(),
        scope.clone(),
        None,
    )
    .await;
    if let Some(snapshot) = result
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .filter(|snapshot| snapshot.error.is_none())
    {
        let _ = crate::auth::catalog::observations::enqueue(
            auth,
            &scope,
            provider,
            &external_id,
            &title,
            snapshot.duration_ms,
        )
        .await;
    }
    result
}

pub(super) async fn open_managed(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
) -> Result<Option<AudioSnapshot>, AudioError> {
    let _picker = service
        .picker
        .try_lock()
        .map_err(|_| AudioError::AudioUnavailable)?;
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let (asset, path) = profile
        .verified_managed(recording)
        .await?
        .ok_or(AudioError::FileMissing)?;
    let Reply::Generation(generation) = service.call(JobRequest::BeginPick).await? else {
        return Err(AudioError::AudioUnavailable);
    };
    service
        .request(Request::OpenManaged {
            path: path.as_os_str().encode_wide().collect(),
            title: asset.title,
            generation,
            target: Target {
                path: profile.path.clone(),
                device: profile.device,
                recording,
            },
            autoplay: true,
        })
        .await
}

pub(super) async fn open_catalog_source(
    service: &AudioService,
    auth: &AuthClient,
    recording: Uuid,
) -> Result<Option<AudioSnapshot>, AudioError> {
    {
        let _picker = service
            .picker
            .try_lock()
            .map_err(|_| AudioError::AudioUnavailable)?;
        let mut profile = LocalAudioProfile::open(auth, None).await?;
        if let Some((asset, path)) = profile.verified_managed(recording).await? {
            let Reply::Generation(generation) = service.call(JobRequest::BeginPick).await? else {
                return Err(AudioError::AudioUnavailable);
            };
            return service
                .request(Request::OpenManaged {
                    path: path.as_os_str().encode_wide().collect(),
                    title: asset.title,
                    generation,
                    target: Target {
                        path: profile.path.clone(),
                        device: profile.device,
                        recording,
                    },
                    autoplay: true,
                })
                .await;
        }
    }
    let resolved = resolve_source(auth, recording)
        .await
        .map_err(|_| AudioError::ExternalAudioUnavailable)?
        .ok_or(AudioError::ExternalSourceMissing)?;
    open_provider_audio(
        service,
        auth,
        resolved.source,
        resolved.title,
        resolved.scope,
        Some(resolved.recording),
    )
    .await
}

async fn open_provider_audio(
    service: &AudioService,
    auth: &AuthClient,
    source: SourceInput,
    title: String,
    scope: ProfileScope,
    recording: Option<Uuid>,
) -> Result<Option<AudioSnapshot>, AudioError> {
    use crate::music::MusicError;

    let _picker = service
        .picker
        .try_lock()
        .map_err(|_| AudioError::AudioUnavailable)?;
    let Reply::Generation(generation) = service.call(JobRequest::BeginPick).await? else {
        return Err(AudioError::AudioUnavailable);
    };
    if profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?
        != scope
    {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let audio =
        tauri::async_runtime::spawn_blocking(move || source.provider.prepare(&source.external_key))
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?
            .map_err(|error| match error {
                MusicError::ProviderUnavailable => AudioError::ExternalProviderUnavailable,
                _ => AudioError::ExternalAudioUnavailable,
            })?;
    let _lease = hold_profile_scope(auth, &scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let target = if let Some(recording) = recording {
        // Catalogue playback records listening history; temporary discovery
        // playback has no recording ID and does not need a database at all.
        crate::auth::sync_snapshot::open_database(&scope.path)
            .await
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        Some(Target {
            path: scope.path,
            device: scope.device,
            recording,
        })
    } else {
        None
    };
    service
        .request(Request::OpenExternal {
            audio,
            title,
            generation,
            target,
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

mod engine;
mod maintenance;
use engine::Engine;
