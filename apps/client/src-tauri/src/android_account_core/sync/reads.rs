use super::*;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogKind {
    Recording,
    Release,
}
impl CatalogKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Release => "release",
        }
    }
}
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LibraryCollection {
    Like,
    SaveAlbum,
    FollowArtist,
}
impl LibraryCollection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Like => "like",
            Self::SaveAlbum => "save_album",
            Self::FollowArtist => "follow_artist",
        }
    }
}
#[derive(Deserialize, Serialize)]
pub(crate) struct RecordingView {
    requested_id: Uuid,
    canonical_id: Uuid,
    recording: Option<Value>,
}
#[derive(Deserialize, Serialize)]
pub(crate) struct CatalogPage {
    items: Vec<Value>,
    next_key: Option<Uuid>,
}
#[derive(Deserialize, Serialize)]
pub(crate) struct CollectionPage {
    items: Vec<Value>,
    next_offset: Option<u32>,
}

impl<I: SyncIo> AccountCore<'_, I> {
    pub(crate) fn recording(&self, id: Uuid) -> Result<RecordingView> {
        if id.is_nil() {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local("recording", json!({"entity_id":id}))
    }
    pub(crate) fn catalog_page(
        &self,
        kind: CatalogKind,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<CatalogPage> {
        if !(1..=100).contains(&limit) {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local(
            "catalog_page",
            json!({"kind":kind.as_str(),"after":after,"limit":limit}),
        )
    }
    pub(crate) fn collection_page(
        &self,
        kind: LibraryCollection,
        offset: u32,
        limit: u32,
    ) -> Result<CollectionPage> {
        if offset > MAX_ROWS as u32 || !(1..=100).contains(&limit) {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.local(
            "collection_page",
            json!({"kind":kind.as_str(),"offset":offset,"limit":limit}),
        )
    }
}
