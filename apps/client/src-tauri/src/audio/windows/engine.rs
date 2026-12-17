use super::*;
use windows::Media::Playback::MediaPlaybackItem;

mod transport;
use transport::Transport;

pub(super) struct Engine {
    track: Option<Track>,
    pub(super) meter: Option<(Target, Meter)>,
    pub(super) journal: Journal,
    volume: f64,
    pub(super) generation: u64,
}

impl Engine {
    pub(super) fn new() -> Self {
        Self {
            track: None,
            meter: None,
            journal: Journal::default(),
            volume: 0.65,
            generation: 0,
        }
    }

    pub(super) fn handle(&mut self, request: Request) -> Result<Option<AudioSnapshot>, AudioError> {
        let read_commands = matches!(&request, Request::Control(Action::Snapshot));
        match request {
            Request::Open {
                path,
                generation,
                target,
            } if generation == self.generation => {
                let track = Track::open(&path, self.volume)?;
                self.interrupt();
                self.meter = target.map(|target| {
                    let meter = Meter::new(target.recording, target.context);
                    (target, meter)
                });
                self.track = Some(track);
            }
            Request::OpenExternal {
                audio,
                title,
                generation,
                target,
            } if generation == self.generation => {
                let path: Vec<u16> = audio.path.as_os_str().encode_wide().collect();
                let mut track = Track::open(&path, self.volume)?;
                track.title = title;
                track.update_metadata(&track.title, "", "");
                track._temporary_audio = Some(audio);
                track.control(Action::Play)?;
                self.interrupt();
                self.meter = target.map(|target| {
                    let meter = Meter::new(target.recording, target.context);
                    (target, meter)
                });
                self.track = Some(track);
            }
            Request::OpenManaged {
                path,
                title,
                generation,
                target,
                autoplay,
            } if generation == self.generation => {
                let mut track = Track::open(&path, self.volume)?;
                track.title = title;
                track.update_metadata(&track.title, "", "");
                if autoplay {
                    track.control(Action::Play)?;
                }
                self.interrupt();
                let meter = Meter::new(target.recording, target.context);
                self.meter = Some((target, meter));
                self.track = Some(track);
            }
            Request::Open { .. } | Request::OpenExternal { .. } | Request::OpenManaged { .. } => {
                return Ok(None)
            }
            Request::Checkpoint => {
                if let Some((target, meter)) = &mut self.meter {
                    self.journal
                        .append(target, meter.checkpoint(Instant::now()));
                }
                return Ok(None);
            }
            Request::Control(Action::Snapshot) => {}
            Request::Control(Action::Metadata {
                generation,
                title,
                artist,
                album,
            }) => {
                if generation == self.generation {
                    if let Some(track) = &self.track {
                        track.update_metadata(&title, &artist, &album);
                    }
                }
            }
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
        let mut snapshot = self.snapshot()?;
        if read_commands {
            snapshot.media_command = self
                .track
                .as_ref()
                .and_then(|track| track.transport.as_ref()?.take());
        }
        Ok(Some(snapshot))
    }

    pub(super) fn sample(&mut self) {
        let (Some(track), Some((target, meter))) = (&self.track, &mut self.meter) else {
            return;
        };
        let Ok(snapshot) = track.snapshot(self.volume, self.generation) else {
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

    pub(super) fn interrupt(&mut self) {
        if let Some((target, mut meter)) = self.meter.take() {
            self.journal
                .append(&target, meter.interrupt(Instant::now()));
        }
    }

    pub(super) fn playback_busy(&self) -> bool {
        self.snapshot().is_ok_and(|snapshot| {
            matches!(
                snapshot.state,
                PlaybackState::Loading | PlaybackState::Playing
            )
        })
    }

    pub(super) fn loaded_path(&self) -> Option<Vec<u16>> {
        self.track.as_ref().map(|track| track.path.clone())
    }

    pub(super) fn snapshot(&self) -> Result<AudioSnapshot, AudioError> {
        match &self.track {
            Some(track) => track.snapshot(self.volume, self.generation),
            None => Ok(AudioSnapshot {
                generation: self.generation,
                title: None,
                state: PlaybackState::Idle,
                position_ms: 0,
                duration_ms: None,
                can_seek: false,
                volume: self.volume,
                error: None,
                media_command: None,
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
    path: Vec<u16>,
    player: MediaPlayer,
    item: MediaPlaybackItem,
    transport: Option<Transport>,
    event: Arc<AtomicU8>,
    ended_token: i64,
    failed_token: i64,
    seeking: Arc<AtomicBool>,
    seek_token: i64,
    // Dropped after the Windows player has been closed by Track::drop.
    _temporary_audio: Option<Arc<crate::music::PreparedAudio>>,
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
        let transport = Transport::attach(&player).ok();
        let item = playback(MediaPlaybackItem::Create(&source))?;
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
            path: path.to_vec(),
            player,
            item,
            transport,
            event,
            ended_token,
            failed_token,
            seeking,
            seek_token,
            _temporary_audio: None,
        };
        track.update_metadata(&track.title, "", "");
        playback(track.player.SetSource(&track.item))?;
        Ok(track)
    }

    fn update_metadata(&self, title: &str, artist: &str, album: &str) {
        if let Err(error) = transport::display(&self.item, title, artist, album) {
            eprintln!("meowwave: system media metadata unavailable: {error}");
        }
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

    fn snapshot(&self, volume: f64, generation: u64) -> Result<AudioSnapshot, AudioError> {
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
            generation,
            title: Some(self.title.clone()),
            state,
            position_ms,
            duration_ms,
            can_seek,
            volume,
            error,
            media_command: None,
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
        self.transport.take();
        let _ = self.player.Close();
    }
}

fn playback<T>(result: windows::core::Result<T>) -> Result<T, AudioError> {
    result.map_err(|_| AudioError::AudioPlaybackFailed)
}
