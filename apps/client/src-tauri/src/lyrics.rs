//! Profile-specific persistent lyrics access. Provider matching and transport
//! are shared by Client and Storage through meowwave-native-music.

#![allow(dead_code)]

pub mod alignment;
pub mod backfill;
mod cache;
#[cfg(windows)]
pub(crate) use cache::upload_original;
pub mod commands;
pub mod edit;
pub mod library;
mod lookup;
mod timing;

pub(crate) use meowwave_native_music::lyrics::{
    provider, service, LyricsError, LyricsFormat, LyricsQuery, LyricsText,
};

#[cfg(test)]
mod tests;
