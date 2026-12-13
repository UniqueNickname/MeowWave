//! Profile-specific persistent lyrics access. Provider matching and transport
//! are shared by Client and Storage through meowwave-native-music.

#![allow(dead_code)]

mod cache;
pub mod commands;
mod lookup;
pub mod library;

pub(crate) use meowwave_native_music::lyrics::{
    provider, service, LyricsError, LyricsFormat, LyricsQuery, LyricsText,
};
#[cfg(test)]
pub(crate) use meowwave_native_music::lyrics::{lrclib, LyricsLine};

#[cfg(test)]
mod tests;
