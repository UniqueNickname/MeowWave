use super::*;

pub(super) async fn read(
    catalog: &Catalog,
    source: SourceId,
    key: &str,
    enabled: bool,
    exhaustive: bool,
) -> (Option<DiscoveryResult>, bool) {
    let cached = async {
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT payload FROM artist_identity_page_snapshots WHERE discovery_id=?",
        )
        .bind(key)
        .fetch_optional(&catalog.database)
        .await
        .ok()?;
        serde_json::from_str(raw?.as_str()).ok()
    };
    if !enabled {
        return (cached.await, false);
    }
    let query = DiscoveryQuery {
        scope: Scope::Artist,
        id: Some(key.to_owned()),
        q: None,
        offset: 0,
    };
    let fetch = async {
        if exhaustive && source == SourceId::Netease {
            catalog
                .netease
                .as_ref()
                .ok_or(MetadataError::Unavailable)?
                .import_artist_page(key)
                .await
        } else if exhaustive && source == SourceId::Monochrome {
            catalog
                .monochrome
                .as_ref()
                .ok_or(MetadataError::Unavailable)?
                .import_artist_page(key)
                .await
        } else if source == SourceId::Deezer {
            search_source(catalog, source, query).await
        } else {
            scoped_page(catalog, Scope::Artist, key).await
        }
    };
    let remote = timeout(Duration::from_secs(if exhaustive { 45 } else { 5 }), fetch).await;
    let Ok(Ok(mut page)) = remote else {
        return (cached.await, true);
    };
    if !crate::source_policy::allows_new(&catalog.database, SourceOperation::Metadata, source).await
    {
        return (cached.await, false);
    }
    if page.artists.is_empty() || (page.albums.is_empty() && page.tracks.is_empty()) || page.partial
    {
        if let Some(saved) = cached.await {
            combine(&mut page, saved);
        }
        return (Some(page), true);
    }
    if let (Some(now), Ok(payload)) = (crate::auth::now_ms(), serde_json::to_string(&page)) {
        if payload.len() <= 262_144 {
            let _ = sqlx::query(
                "INSERT INTO artist_identity_page_snapshots VALUES(?,?,?)
                 ON CONFLICT(discovery_id) DO UPDATE SET payload=excluded.payload, observed_at=excluded.observed_at
                 WHERE excluded.observed_at>=artist_identity_page_snapshots.observed_at",
            ).bind(key).bind(payload).bind(now).execute(&catalog.database).await;
        }
    }
    (Some(page), false)
}

fn combine(page: &mut DiscoveryResult, previous: DiscoveryResult) {
    fn append<T>(current: &mut Vec<T>, previous: Vec<T>, id: impl Fn(&T) -> &str) {
        let mut known: HashSet<String> = current.iter().map(|item| id(item).to_owned()).collect();
        current.extend(
            previous
                .into_iter()
                .filter(|item| known.insert(id(item).to_owned())),
        );
    }
    append(&mut page.artists, previous.artists, |item| &item.id);
    append(&mut page.albums, previous.albums, |item| &item.id);
    append(&mut page.tracks, previous.tracks, |item| &item.id);
}
