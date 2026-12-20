//! Administrative edits of exact writable catalog UUIDs, never the read-only snapshot.
mod album;
mod archive;
mod artist;
mod model;
mod recording;
mod state;
mod write;

pub(crate) use album::save_album;
pub(crate) use archive::{apply_archive, preview, validate, ArchiveTarget};
pub(crate) use artist::preview_artist;
pub(crate) use model::{Command, Entity, Kind};
pub(crate) use recording::{
    augment_recording_view, preview_recording, save_recording, PreviewDraft,
};
pub(crate) use state::read;
pub(crate) use write::apply;
