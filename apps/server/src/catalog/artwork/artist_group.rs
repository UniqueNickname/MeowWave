use meowwave_native_music::{
    discovery_id::{Entity, ScopedProvider},
    provider_registry::central::{SourceId, SourceOperation},
};
use uuid::Uuid;

use super::{discovery, AuthFailure, Catalog, Image};

pub(super) async fn public(
    catalog: &Catalog,
    artist: Uuid,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT d.discovery_id, d.artwork FROM canonical_discovery_artist_identities d
         WHERE d.artist_id=? AND d.artwork IS NOT NULL
           AND EXISTS(SELECT 1 FROM artist_identity_members m WHERE m.canonical_id=d.artist_id)
         ORDER BY d.discovery_id LIMIT 12",
    )
    .bind(artist.to_string())
    .fetch_all(&catalog.database)
    .await?;
    if rows.is_empty() {
        return Ok(None);
    }
    let Some(policy) = crate::source_policy::server_rules(&catalog.database).await else {
        return Ok(None);
    };
    let mut candidates = Vec::new();
    for (id, url) in rows {
        let (source, url) = match Entity::Artist.scoped(&id) {
            Some(ScopedProvider::Monochrome) => (
                SourceId::Monochrome,
                meowwave_native_music::monochrome_artwork::cover_url(&url),
            ),
            Some(ScopedProvider::Netease) => (
                SourceId::Netease,
                meowwave_native_music::netease_artwork::cover_url(&url),
            ),
            Some(ScopedProvider::Bandcamp) => (
                SourceId::Bandcamp,
                meowwave_native_music::bandcamp_artwork::cover_url(&url),
            ),
            None if Entity::Artist.valid(&id) => {
                (SourceId::Deezer, discovery::trusted_artist_url(&url))
            }
            _ => continue,
        };
        let Some((rule, url)) = policy.rule(SourceOperation::Artwork, source).zip(url) else {
            continue;
        };
        if policy.allows(SourceOperation::Artwork, source) {
            candidates.push((rule.priority, source, url));
        }
    }
    candidates.sort_by_key(|(priority, _, _)| *priority);
    for (_, source, url) in candidates {
        if crate::source_policy::allows_new(&catalog.database, SourceOperation::Artwork, source)
            .await
        {
            if let Some(image) = discovery::fetch_bound_cover(catalog, url, account).await? {
                return Ok(Some(image));
            }
        }
    }
    Ok(None)
}
