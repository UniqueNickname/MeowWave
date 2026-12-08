mod acknowledgement;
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
use crate::auth::{
    availability::Report,
    sync_snapshot::{open_database, profile_path, require_profile, upsert_key},
    Session, Url,
};

use acknowledgement::{acknowledge, acknowledge_listening};
use batch::encode_batch;
use models::{BatchReply, ItemEdit, PendingEdit, Receipt, ReceiptStatus, TitlePayload};
use models::{BATCH_LIMIT, LISTENING_PAYLOAD_LIMIT, REQUEST_LIMIT, RESPONSE_LIMIT};
use receipts::apply_receipts;
use revision::known_playlist_revision;

pub(in crate::auth) use acknowledgement::prune_confirmed;
pub(crate) use conflicts::*;
pub(super) use items::{insert, move_item, remove};
pub(in crate::auth) use models::MetadataPatch;
pub(super) use playlist::create;
pub(in crate::auth) use playlist::{delete, edit_metadata};
pub(in crate::auth) use replay::replay;

#[cfg(test)]
mod tests;
