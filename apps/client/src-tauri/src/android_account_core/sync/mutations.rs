use super::outbox::LikeView;
use super::*;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CollectionKind {
    SaveAlbum,
    FollowArtist,
}

impl CollectionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::SaveAlbum => "save_album",
            Self::FollowArtist => "follow_artist",
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum PlaylistMutation {
    Create {
        title: String,
        description: Option<String>,
    },
    Edit {
        title: Option<String>,
        description: Option<String>,
        cover: Option<String>,
    },
    Delete,
    Insert {
        recording_id: Uuid,
        after_item_id: Option<Uuid>,
    },
    Move {
        item_id: Uuid,
        after_item_id: Option<Uuid>,
    },
    Remove {
        item_id: Uuid,
    },
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PlaylistView {
    playlist_id: Uuid,
    playlist: Option<Value>,
    items: Vec<Value>,
    next_offset: Option<u32>,
    pending: bool,
    conflict: bool,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PlaylistList {
    items: Vec<Value>,
    next_offset: Option<u32>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConflictStream {
    Like,
    SaveAlbum,
    FollowArtist,
    Playlist,
}

impl ConflictStream {
    fn as_str(self) -> &'static str {
        match self {
            Self::Like => "like",
            Self::SaveAlbum => "save_album",
            Self::FollowArtist => "follow_artist",
            Self::Playlist => "playlist_item",
        }
    }
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Conflicts {
    items: Vec<Value>,
}

fn valid_title(title: &str) -> bool {
    !title.trim().is_empty() && title.chars().count() <= 200 && !title.chars().any(char::is_control)
}
fn valid_description(description: Option<&str>) -> bool {
    description.is_none_or(|value| value.chars().count() <= 2000)
}

impl PlaylistMutation {
    fn operation(self, playlist_id: Option<Uuid>) -> Result<(Uuid, &'static str, Value)> {
        let invalid = AccountError("VALIDATION_FAILED");
        if playlist_id.is_some_and(|id| id.is_nil()) {
            return Err(invalid);
        }
        if let Self::Create { title, description } = self {
            if !valid_title(&title) || !valid_description(description.as_deref()) {
                return Err(invalid);
            }
            return Ok((
                playlist_id.unwrap_or_else(Uuid::new_v4),
                "playlist_create",
                json!({"title":title,"description":description}),
            ));
        }
        let playlist = playlist_id.ok_or(invalid)?;
        let (kind, payload) = match self {
            Self::Create { .. } => unreachable!(),
            Self::Edit {
                title,
                description,
                cover,
            } => {
                if title.as_deref().is_some_and(|title| !valid_title(title))
                    || !valid_description(description.as_deref())
                    || cover
                        .as_ref()
                        .is_some_and(|v| v.len() > 2048 || v.chars().any(char::is_control))
                    || (title.is_none() && description.is_none() && cover.is_none())
                {
                    return Err(invalid);
                }
                let mut patch = serde_json::Map::new();
                for (field, value) in [
                    ("title", title),
                    ("description", description),
                    ("cover", cover),
                ] {
                    if let Some(value) = value {
                        patch.insert(field.into(), json!(value));
                    }
                }
                ("playlist_edit", Value::Object(patch))
            }
            Self::Delete => ("playlist_delete", json!({})),
            Self::Insert {
                recording_id,
                after_item_id,
            } => {
                if recording_id.is_nil() || after_item_id.is_some_and(|id| id.is_nil()) {
                    return Err(invalid);
                }
                (
                    "playlist_item",
                    json!({"action":"insert","item_id":Uuid::new_v4(),"recording_id":recording_id,"after_item_id":after_item_id}),
                )
            }
            Self::Move {
                item_id,
                after_item_id,
            } => {
                if item_id.is_nil() || after_item_id.is_some_and(|id| id.is_nil() || id == item_id)
                {
                    return Err(invalid);
                }
                (
                    "playlist_item",
                    json!({"action":"move","item_id":item_id,"after_item_id":after_item_id}),
                )
            }
            Self::Remove { item_id } => {
                if item_id.is_nil() {
                    return Err(invalid);
                }
                (
                    "playlist_item",
                    json!({"action":"remove","item_id":item_id}),
                )
            }
        };
        Ok((playlist, kind, payload))
    }
}

fn page(offset: u32, limit: u32) -> Result<()> {
    if offset > MAX_ROWS as u32 || !(1..=100).contains(&limit) {
        return Err(AccountError("VALIDATION_FAILED"));
    }
    Ok(())
}

impl<I: SyncIo> AccountCore<'_, I> {
    pub(super) fn local<T: DeserializeOwned>(&self, action: &str, args: Value) -> Result<T> {
        let (file, _) = self.load()?;
        let s = file
            .session
            .as_ref()
            .filter(|s| s.can_read_offline())
            .ok_or(AccountError("AUTH_FORBIDDEN"))?;
        let value = self.0.project(s.server, s.user.id, action, args)?;
        serde_json::from_value(value).map_err(|_| AccountError("SYNC_STORAGE_UNAVAILABLE"))
    }

    pub(crate) fn collection_state(&self, kind: CollectionKind, entity: Uuid) -> Result<LikeView> {
        if entity.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local(
            "collection_state",
            json!({"kind":kind.as_str(),"entity_id":entity}),
        )
    }

    pub(crate) fn set_collection(
        &self,
        kind: CollectionKind,
        entity: Uuid,
        active: bool,
    ) -> Result<LikeView> {
        if entity.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local(
            "enqueue_collection",
            json!({"kind":kind.as_str(),"entity_id":entity,"active":active,"op_id":Uuid::new_v4()}),
        )
    }

    pub(crate) fn playlist_mutate(
        &self,
        id: Option<Uuid>,
        mutation: PlaylistMutation,
    ) -> Result<PlaylistView> {
        let (id, kind, payload) = mutation.operation(id)?;
        self.local(
            "playlist_mutate",
            json!({"kind":kind,"entity_id":id,"op_id":Uuid::new_v4(),"payload":payload}),
        )
    }

    pub(crate) fn playlist_read(&self, id: Uuid, offset: u32, limit: u32) -> Result<PlaylistView> {
        page(offset, limit)?;
        if id.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local(
            "playlist_read",
            json!({"entity_id":id,"offset":offset,"limit":limit}),
        )
    }

    pub(crate) fn playlist_list(&self, offset: u32, limit: u32) -> Result<PlaylistList> {
        page(offset, limit)?;
        self.local("playlist_list", json!({"offset":offset,"limit":limit}))
    }

    pub(crate) fn conflicts(&self) -> Result<Conflicts> {
        self.local("conflicts", json!({}))
    }

    fn resolve_conflict(
        &self,
        action: &str,
        stream: ConflictStream,
        entity: Uuid,
    ) -> Result<SyncView> {
        if entity.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let stored: Stored =
            self.local(action, json!({"kind":stream.as_str(),"entity_id":entity}))?;
        Ok(
            stored.view(if stored.cursor.is_some() && stored.request_id.is_none() {
                "ready"
            } else {
                "syncing"
            }),
        )
    }

    pub(crate) fn discard_conflict(
        &self,
        stream: ConflictStream,
        entity: Uuid,
    ) -> Result<SyncView> {
        self.resolve_conflict("discard_conflict", stream, entity)
    }

    pub(crate) fn retry_conflict(&self, stream: ConflictStream, entity: Uuid) -> Result<SyncView> {
        self.resolve_conflict("retry_conflict", stream, entity)
    }
}
