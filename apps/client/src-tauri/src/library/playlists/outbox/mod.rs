use reqwest::Url;

mod acknowledgement;
mod availability_recovery;
mod batch;
mod conflicts;
mod items;
mod models;
mod playlist;
mod receipts;
mod replay;
mod revision;

#[cfg(test)]
use serde_json::{json, Value};
#[cfg(test)]
use sqlx::{Connection, SqliteConnection};

use super::{
    cache, AuthClient, AuthError, Playlist, PlaylistInput, PlaylistInsert, PlaylistSyncStatus, Uuid,
};
use crate::{
    auth::{require_profile, Session},
    library::{
        availability::Report,
        profile_db::{open_database, profile_path},
        projection_keys::upsert_key,
    },
};

use acknowledgement::{acknowledge, acknowledge_listening};
use batch::encode_batch;
use models::{BatchReply, ItemEdit, PendingEdit, Receipt, ReceiptStatus, TitlePayload};
use models::{BATCH_LIMIT, LISTENING_PAYLOAD_LIMIT, REQUEST_LIMIT, RESPONSE_LIMIT};
use receipts::apply_receipts;
use revision::known_playlist_revision;

pub(in crate::library) use acknowledgement::prune_confirmed;
pub(crate) use conflicts::*;
pub(super) use items::{insert, move_item, remove};
pub(in crate::library) use models::MetadataPatch;
pub(super) use playlist::{create, delete_confirmed};
pub(in crate::library) use playlist::{delete, edit_metadata};
pub(in crate::library) use replay::replay;

#[cfg(test)]
mod tests;
