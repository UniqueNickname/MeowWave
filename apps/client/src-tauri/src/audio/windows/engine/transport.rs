//! WinRT SMTC: native play/pause, queue navigation delegated to the UI.
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use windows::{
    core::{Result, HSTRING},
    Foundation::TypedEventHandler,
    Media::{
        MediaPlaybackType,
        Playback::{
            MediaCommandEnablingRule, MediaPlaybackCommandManager,
            MediaPlaybackCommandManagerNextReceivedEventArgs,
            MediaPlaybackCommandManagerPreviousReceivedEventArgs, MediaPlaybackItem, MediaPlayer,
        },
    },
};

use crate::audio::{media_queue::MediaQueue, MediaCommand};

pub(super) struct Transport {
    manager: MediaPlaybackCommandManager,
    next: i64,
    previous: i64,
}

impl Transport {
    pub(super) fn attach(
        player: &MediaPlayer,
        track_id: Uuid,
        pending: Arc<Mutex<MediaQueue>>,
    ) -> Result<Self> {
        let manager = player.CommandManager()?;
        manager.SetIsEnabled(true)?;
        manager
            .NextBehavior()?
            .SetEnablingRule(MediaCommandEnablingRule::Always)?;
        manager
            .PreviousBehavior()?
            .SetEnablingRule(MediaCommandEnablingRule::Always)?;
        let next_pending = pending.clone();
        let next = manager.NextReceived(&TypedEventHandler::<
            MediaPlaybackCommandManager,
            MediaPlaybackCommandManagerNextReceivedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                args.SetHandled(true)?;
                next_pending
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .push(track_id, MediaCommand::Next);
            }
            Ok(())
        }))?;
        let previous_pending = pending.clone();
        let previous = match manager.PreviousReceived(&TypedEventHandler::<
            MediaPlaybackCommandManager,
            MediaPlaybackCommandManagerPreviousReceivedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                args.SetHandled(true)?;
                previous_pending
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .push(track_id, MediaCommand::Previous);
            }
            Ok(())
        })) {
            Ok(token) => token,
            Err(error) => {
                let _ = manager.RemoveNextReceived(next);
                return Err(error);
            }
        };
        Ok(Self {
            manager,
            next,
            previous,
        })
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        let _ = self.manager.RemoveNextReceived(self.next);
        let _ = self.manager.RemovePreviousReceived(self.previous);
        let _ = self.manager.SetIsEnabled(false);
    }
}

pub(super) fn display(
    item: &MediaPlaybackItem,
    title: &str,
    artist: &str,
    album: &str,
) -> Result<()> {
    let properties = item.GetDisplayProperties()?;
    properties.SetType(MediaPlaybackType::Music)?;
    let music = properties.MusicProperties()?;
    music.SetTitle(&HSTRING::from(title))?;
    music.SetArtist(&HSTRING::from(artist))?;
    music.SetAlbumTitle(&HSTRING::from(album))?;
    item.ApplyDisplayProperties(&properties)
}
