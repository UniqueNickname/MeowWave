use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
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
use crate::auth::{local_audio::LocalAudioProfile, AuthClient};

const TICKS_PER_MS: u64 = 10_000;

enum Request {
    Open {
        path: Vec<u16>,
        generation: u64,
        target: Option<Target>,
    },
    Control(Action),
    Checkpoint,
}

enum Reply {
    Snapshot(Option<AudioSnapshot>),
    Generation(u64),
}

struct Job {
    request: JobRequest,
    reply: oneshot::Sender<Result<Reply, AudioError>>,
}

enum JobRequest {
    Audio(Request),
    BeginPick,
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
            Reply::Generation(_) => Err(AudioError::AudioUnavailable),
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

struct Engine {
    track: Option<Track>,
    meter: Option<(Target, Meter)>,
    journal: Journal,
    volume: f64,
    generation: u64,
}

impl Engine {
    fn new() -> Self {
        Self {
            track: None,
            meter: None,
            journal: Journal::default(),
            volume: 0.65,
            generation: 0,
        }
    }

    fn handle(&mut self, request: Request) -> Result<Option<AudioSnapshot>, AudioError> {
        match request {
            Request::Open {
                path,
                generation,
                target,
            } if generation == self.generation => {
                let track = Track::open(&path, self.volume)?;
                self.interrupt();
                self.meter = target.map(|target| {
                    let meter = Meter::new(target.recording);
                    (target, meter)
                });
                self.track = Some(track);
            }
            Request::Open { .. } => return Ok(None),
            Request::Checkpoint => {
                if let Some((target, meter)) = &mut self.meter {
                    self.journal
                        .append(target, meter.checkpoint(Instant::now()));
                }
                return Ok(None);
            }
            Request::Control(Action::Snapshot) => {}
            Request::Control(Action::Stop) => {
                self.generation = self.generation.wrapping_add(1);
                self.interrupt();
                self.track = None;
            }
            Request::Control(Action::Volume { value }) => {
                if !(0.0..=1.0).contains(&value) {
                    return Err(AudioError::AudioPlaybackFailed);
                }
                if let Some(track) = &self.track {
                    playback(track.player.SetVolume(value))?;
                }
                self.volume = value;
            }
            Request::Control(action) => {
                if let Some(track) = &self.track {
                    let seek = matches!(action, Action::Seek { .. });
                    track.control(action)?;
                    if seek {
                        if let Some((_, meter)) = &mut self.meter {
                            meter.seek();
                        }
                    }
                }
            }
        }
        self.snapshot().map(Some)
    }

    fn sample(&mut self) {
        let (Some(track), Some((target, meter))) = (&self.track, &mut self.meter) else {
            return;
        };
        let Ok(snapshot) = track.snapshot(self.volume) else {
            meter.reset_clock();
            return;
        };
        let events = meter.observe(
            Instant::now(),
            snapshot.position_ms,
            snapshot.duration_ms,
            snapshot.state,
            track.seeking.load(Ordering::Acquire),
        );
        self.journal.append(target, events);
    }

    fn interrupt(&mut self) {
        if let Some((target, mut meter)) = self.meter.take() {
            self.journal
                .append(&target, meter.interrupt(Instant::now()));
        }
    }

    fn snapshot(&self) -> Result<AudioSnapshot, AudioError> {
        match &self.track {
            Some(track) => track.snapshot(self.volume),
            None => Ok(AudioSnapshot {
                title: None,
                state: PlaybackState::Idle,
                position_ms: 0,
                duration_ms: None,
                can_seek: false,
                volume: self.volume,
                error: None,
            }),
        }
    }
}

#[derive(Clone, Copy)]
#[repr(u8)]
enum TrackEvent {
    Active,
    Ended,
    Unsupported,
    Failed,
}

struct Track {
    title: String,
    player: MediaPlayer,
    event: Arc<AtomicU8>,
    ended_token: i64,
    failed_token: i64,
    seeking: Arc<AtomicBool>,
    seek_token: i64,
}

impl Track {
    fn open(path: &[u16], volume: f64) -> Result<Self, AudioError> {
        let owned_path = OsString::from_wide(path);
        let path_name = Path::new(&owned_path);
        let file_name = path_name.file_name().ok_or(AudioError::FileMissing)?;
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from_wide(path))
            .and_then(|pending| pending.join())
            .map_err(|_| AudioError::FileMissing)?;
        let source = MediaSource::CreateFromStorageFile(&file)
            .map_err(|_| AudioError::AudioFormatUnsupported)?;
        let player = playback(MediaPlayer::new())?;
        playback(player.SetAutoPlay(false))?;
        playback(playback(player.CommandManager())?.SetIsEnabled(false))?;
        playback(player.SetVolume(volume))?;
        let event = Arc::new(AtomicU8::new(TrackEvent::Active as u8));
        let failed_event = event.clone();
        let failed_token = playback(player.MediaFailed(&TypedEventHandler::<
            MediaPlayer,
            MediaPlayerFailedEventArgs,
        >::new(move |_, args| {
            let status = if args.as_ref().and_then(|args| args.Error().ok())
                == Some(MediaPlayerError::SourceNotSupported)
            {
                TrackEvent::Unsupported
            } else {
                TrackEvent::Failed
            };
            failed_event.store(status as u8, Ordering::Relaxed);
            Ok(())
        })))?;
        let ended_event = event.clone();
        let ended_token = playback(player.MediaEnded(&TypedEventHandler::new(move |_, _| {
            let _ = ended_event.compare_exchange(
                TrackEvent::Active as u8,
                TrackEvent::Ended as u8,
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            Ok(())
        })))?;
        let seeking = Arc::new(AtomicBool::new(false));
        let seek_completed = seeking.clone();
        let seek_token = playback(playback(player.PlaybackSession())?.SeekCompleted(
            &TypedEventHandler::new(move |_, _| {
                seek_completed.store(false, Ordering::Release);
                Ok(())
            }),
        ))?;
        let track = Self {
            title: file_name.to_string_lossy().into_owned(),
            player,
            event,
            ended_token,
            failed_token,
            seeking,
            seek_token,
        };
        playback(track.player.SetSource(&source))?;
        Ok(track)
    }

    fn control(&self, action: Action) -> Result<(), AudioError> {
        match action {
            Action::Play => {
                if self.event.load(Ordering::Relaxed) == TrackEvent::Ended as u8 {
                    self.seek(0)?;
                }
                playback(self.player.Play())
            }
            Action::Pause => playback(self.player.Pause()),
            Action::Seek { position_ms } => self.seek(position_ms),
            _ => Ok(()),
        }
    }

    fn seek(&self, position_ms: u64) -> Result<(), AudioError> {
        let session = playback(self.player.PlaybackSession())?;
        if !playback(session.CanSeek())? {
            return Err(AudioError::SeekUnsupported);
        }
        let duration = playback(session.NaturalDuration())?.Duration.max(0) as u64;
        let position = position_ms.saturating_mul(TICKS_PER_MS).min(duration);
        self.seeking.store(true, Ordering::Release);
        if let Err(error) = playback(session.SetPosition(TimeSpan {
            Duration: position as i64,
        })) {
            self.seeking.store(false, Ordering::Release);
            return Err(error);
        }
        let _ = self.event.compare_exchange(
            TrackEvent::Ended as u8,
            TrackEvent::Active as u8,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
        Ok(())
    }

    fn snapshot(&self, volume: f64) -> Result<AudioSnapshot, AudioError> {
        let event = self.event.load(Ordering::Relaxed);
        let error = match event {
            event if event == TrackEvent::Unsupported as u8 => {
                Some(AudioError::AudioFormatUnsupported)
            }
            event if event == TrackEvent::Failed as u8 => Some(AudioError::AudioPlaybackFailed),
            _ => None,
        };
        let (state, position_ms, duration_ms, can_seek) = if error.is_some() {
            (PlaybackState::Error, 0, None, false)
        } else {
            let session = playback(self.player.PlaybackSession())?;
            let position = playback(session.Position())?.Duration.max(0) as u64 / TICKS_PER_MS;
            let duration =
                playback(session.NaturalDuration())?.Duration.max(0) as u64 / TICKS_PER_MS;
            let state = match playback(session.PlaybackState())? {
                _ if event == TrackEvent::Ended as u8 => PlaybackState::Ended,
                MediaPlaybackState::Playing => PlaybackState::Playing,
                MediaPlaybackState::Opening | MediaPlaybackState::Buffering => {
                    PlaybackState::Loading
                }
                _ => PlaybackState::Paused,
            };
            (
                state,
                position,
                (duration > 0).then_some(duration),
                playback(session.CanSeek())? && duration > 0,
            )
        };
        Ok(AudioSnapshot {
            title: Some(self.title.clone()),
            state,
            position_ms,
            duration_ms,
            can_seek,
            volume,
            error,
        })
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        let _ = self.player.Pause();
        let _ = self.player.RemoveMediaEnded(self.ended_token);
        let _ = self.player.RemoveMediaFailed(self.failed_token);
        if let Ok(session) = self.player.PlaybackSession() {
            let _ = session.RemoveSeekCompleted(self.seek_token);
        }
        let _ = self.player.Close();
    }
}

fn playback<T>(result: windows::core::Result<T>) -> Result<T, AudioError> {
    result.map_err(|_| AudioError::AudioPlaybackFailed)
}

#[cfg(test)]
mod tests {
    use std::{
        os::windows::ffi::OsStrExt,
        thread,
        time::{Duration, Instant},
    };

    use super::*;

    #[test]
    fn stopping_invalidates_a_file_picker_completion() {
        let mut engine = Engine::new();
        engine.handle(Request::Control(Action::Stop)).unwrap();
        let opened = engine
            .handle(Request::Open {
                path: vec![],
                generation: 0,
                target: None,
            })
            .unwrap();
        assert!(opened.is_none());
        let state = engine.snapshot().unwrap();
        assert_eq!(state.state, PlaybackState::Idle);
        assert!(state.title.is_none());
    }

    #[test]
    fn missing_linked_file_is_reported_by_the_native_engine() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("missing.wav");
            let audio = AudioService::new().unwrap();
            let result = audio
                .request(Request::Open {
                    path: path.as_os_str().encode_wide().collect(),
                    generation: 0,
                    target: None,
                })
                .await;
            assert!(matches!(result, Err(AudioError::FileMissing)));
        });
    }

    #[test]
    #[ignore = "requires an interactive Windows audio endpoint"]
    fn winrt_plays_pauses_and_seeks_a_local_wav() {
        tauri::async_runtime::block_on(async {
            let directory = tempfile::tempdir().unwrap();
            let file = directory.path().join("тестовый.wav");
            let frame_count = 40_000u32;
            let data_size = frame_count * 2;
            let mut wav = b"RIFF".to_vec();
            wav.extend_from_slice(&(36 + data_size).to_le_bytes());
            wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
            wav.extend_from_slice(&8000u32.to_le_bytes());
            wav.extend_from_slice(&16000u32.to_le_bytes());
            wav.extend_from_slice(b"\x02\0\x10\0data");
            wav.extend_from_slice(&data_size.to_le_bytes());
            wav.resize(wav.len() + data_size as usize, 0);
            std::fs::write(&file, wav).unwrap();

            let audio = AudioService::new().unwrap();
            audio.control(Action::Volume { value: 0.0 }).await.unwrap();
            let target = Target {
                path: directory.path().join("profile.sqlite"),
                device: Uuid::new_v4(),
                recording: Uuid::new_v4(),
            };
            let mut database = crate::auth::sync_snapshot::open_database(&target.path)
                .await
                .unwrap();
            let opened = audio
                .request(Request::Open {
                    path: file.as_os_str().encode_wide().collect(),
                    generation: 0,
                    target: Some(target.clone()),
                })
                .await
                .unwrap()
                .unwrap();
            assert_eq!(opened.title.as_deref(), Some("тестовый.wav"));
            assert_ne!(opened.state, PlaybackState::Playing);
            audio.control(Action::Play).await.unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                let state = audio.control(Action::Snapshot).await.unwrap();
                assert!(state.error.is_none(), "{state:?}");
                if state.state == PlaybackState::Playing && state.position_ms > 100 {
                    assert_eq!(state.duration_ms, Some(5000));
                    break;
                }
                assert!(Instant::now() < deadline, "{state:?}");
                thread::sleep(Duration::from_millis(40));
            }
            audio.control(Action::Pause).await.unwrap();
            audio
                .control(Action::Seek { position_ms: 2000 })
                .await
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                let state = audio.control(Action::Snapshot).await.unwrap();
                if state.state == PlaybackState::Paused
                    && (1900..=2100).contains(&state.position_ms)
                {
                    assert_eq!(state.volume, 0.0);
                    break;
                }
                assert!(Instant::now() < deadline, "{state:?}");
                thread::sleep(Duration::from_millis(40));
            }
            assert_eq!(
                audio.control(Action::Stop).await.unwrap().state,
                PlaybackState::Idle
            );
            let (kind, played_ms, recording): (String, i64, String) = sqlx::query_as(
                "SELECT json_extract(payload, '$.kind'), json_extract(payload, '$.played_ms'),
                        json_extract(payload, '$.recording_id') FROM playback_journal ORDER BY seq DESC LIMIT 1",
            ).fetch_one(&mut database).await.unwrap();
            assert_eq!(kind, "interrupted");
            assert_eq!(recording, target.recording.to_string());
            assert!((1..2000).contains(&played_ms));
        });
    }
}
