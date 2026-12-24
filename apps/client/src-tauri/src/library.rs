//! Native library workflows. Session access remains in auth, profile storage
//! and identity are shared by catalog, local files, sync and outbox.
#[cfg(windows)]
use std::path::{Path, PathBuf};

use reqwest::Url;
use uuid::Uuid;

use crate::auth::{api, endpoint, send_empty, AuthClient, AuthError, Session, Status};

pub(crate) mod ai_admin;
pub(crate) mod availability;
pub(crate) mod catalog;
pub(crate) mod collection_files;
pub(crate) mod import_collections;
pub(crate) mod likes;
#[cfg(windows)]
pub(crate) mod local_audio;
pub(crate) mod local_audio_scan;
pub(crate) mod local_profile;
pub(crate) mod lyrics_profile;
pub(crate) mod lyrics_storage;
pub(crate) mod playlists;
pub(crate) mod profile_db;
pub(crate) mod projection_keys;
pub(crate) mod recommendation_admin;
pub(crate) mod recommendations;
pub(crate) mod source_policy_admin;
pub(crate) mod storage_admin;
#[cfg(windows)]
pub(crate) mod storage_audio_sync;
#[cfg(windows)]
pub(crate) mod storage_fallback;
pub(crate) mod sync_snapshot;
pub(crate) mod yandex;
pub(crate) mod youtube_account;
