//! Administrative edits of exact writable catalog UUIDs, never the read-only snapshot.
mod archive;
mod model;
mod state;
mod write;

pub(crate) use archive::{apply_archive, preview, validate, ArchiveTarget};
pub(crate) use model::{Command, Entity, Kind};
pub(crate) use state::read;
pub(crate) use write::apply;
