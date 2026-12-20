//! The shared egress contract for existing metadata and artwork providers.
//! Call on cache misses, after throttling, before sending a network request.
use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
use sqlx::SqlitePool;

#[derive(Clone, Copy)]
pub(crate) struct NetworkSource(SourceOperation, SourceId);

pub(crate) const MUSICBRAINZ: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Musicbrainz);
pub(crate) const BANDCAMP: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Bandcamp);
pub(crate) const NETEASE: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Netease);
pub(crate) const DEEZER: NetworkSource = NetworkSource(SourceOperation::Metadata, SourceId::Deezer);
pub(crate) const ITUNES: NetworkSource = NetworkSource(SourceOperation::Metadata, SourceId::Itunes);
pub(crate) const YOUTUBE: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Youtube);
pub(crate) const YANDEX: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::YandexMusic);
pub(crate) const CAA: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::CoverArtArchive);
pub(crate) const BANDCAMP_ARTWORK: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::Bandcamp);
pub(crate) const NETEASE_ARTWORK: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::Netease);
pub(crate) const DEEZER_ARTWORK: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::Deezer);

impl NetworkSource {
    pub(crate) async fn permitted(self, db: &SqlitePool) -> bool {
        crate::source_policy::allows_new(db, self.0, self.1).await
    }
}

/// Keep callers' fallback order for equal configured priorities. Installing
/// an order changes neither their capability nor what qualifies as evidence.
pub(crate) async fn metadata_order(
    db: &SqlitePool,
    mut candidates: Vec<SourceId>,
) -> Vec<SourceId> {
    let Some(policy) = crate::source_policy::server_rules(db).await else {
        return Vec::new();
    };
    candidates.retain(|id| policy.allows(SourceOperation::Metadata, *id));
    candidates.sort_by_key(|id| {
        policy
            .rule(SourceOperation::Metadata, *id)
            .map_or(u8::MAX, |rule| rule.priority)
    });
    candidates
}

pub(crate) const MONOCHROME: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Monochrome);
pub(crate) const MONOCHROME_ARTWORK: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::Monochrome);
pub(crate) const KHINSIDER: NetworkSource =
    NetworkSource(SourceOperation::Metadata, SourceId::Khinsider);
pub(crate) const KHINSIDER_ARTWORK: NetworkSource =
    NetworkSource(SourceOperation::Artwork, SourceId::Khinsider);
