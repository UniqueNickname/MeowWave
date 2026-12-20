//! Exact Bandcamp artwork fallbacks for previously imported catalog items.
use meowwave_native_music::{bandcamp_artwork::cover_url, discovery_id::Entity};
use reqwest::Url;
use uuid::Uuid;

use super::{discovery, AuthFailure, Catalog, Image};
use crate::metadata::source::BANDCAMP_ARTWORK;

pub(super) async fn fetch(
    catalog: &Catalog,
    kind: Entity,
    id: &str,
    known: Option<Url>,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if kind.bandcamp_number(id).is_none() || !BANDCAMP_ARTWORK.permitted(&catalog.database).await {
        return Ok(None);
    }
    let url = if known.is_some() {
        known
    } else if let Some(provider) = catalog.bandcamp.as_ref() {
        provider.exact_cover(kind, id).await
    } else {
        None
    };
    let Some(url) = url else { return Ok(None) };
    discovery::fetch_bound_cover(catalog, url, account).await
}

pub(super) async fn recording(
    catalog: &Catalog,
    recording: Uuid,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if !BANDCAMP_ARTWORK.permitted(&catalog.database).await {
        return Ok(None);
    }
    let id: Option<String> = sqlx::query_scalar(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
            JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT json_extract(e.value,'$.discovery_id') FROM metadata_evidence e
          WHERE e.entity_id IN (SELECT id FROM chain) AND e.kind='recording'
            AND e.field='metadata' AND e.origin='bandcamp'
          ORDER BY e.observed_at DESC,e.id DESC LIMIT 1",
    )
    .bind(recording.to_string())
    .fetch_optional(&catalog.database)
    .await?
    .flatten();
    let Some(id) = id else { return Ok(None) };
    fetch(catalog, Entity::Track, &id, None, account).await
}

pub(super) async fn artist(
    catalog: &Catalog,
    artist: Uuid,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if !BANDCAMP_ARTWORK.permitted(&catalog.database).await {
        return Ok(None);
    }
    let link: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT discovery_id,artwork FROM discovery_artist_identities WHERE artist_id=?",
    )
    .bind(artist.to_string())
    .fetch_optional(&catalog.database)
    .await?;
    let Some((id, url)) = link else {
        return Ok(None);
    };
    fetch(
        catalog,
        Entity::Artist,
        &id,
        url.as_deref().and_then(cover_url),
        account,
    )
    .await
}
