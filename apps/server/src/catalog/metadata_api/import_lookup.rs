//! Metadata-only plan and lookup for collection reconciliation.
use super::*;
use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LookupQuery {
    title: String,
    artist: String,
}

fn installed(catalog: &Catalog) -> Vec<SourceId> {
    [
        (SourceId::Musicbrainz, catalog.metadata.is_some()),
        (SourceId::Deezer, catalog.discovery.is_some()),
        (SourceId::Bandcamp, catalog.bandcamp.is_some()),
        (SourceId::Netease, catalog.netease.is_some()),
        (SourceId::Monochrome, catalog.monochrome.is_some()),
        (SourceId::Khinsider, catalog.khinsider.is_some()),
    ]
    .into_iter()
    .filter_map(|(id, ready)| ready.then_some(id))
    .collect()
}

pub(super) async fn plan(catalog: &Catalog) -> Result<Vec<SourceId>, AuthFailure> {
    let rules = crate::source_policy::server_rules(&catalog.database)
        .await
        .ok_or(AuthFailure::Unavailable)?;
    let mut candidates = installed(catalog);
    candidates.retain(|id| rules.allows(SourceOperation::Metadata, *id));
    candidates.sort_by_key(|id| {
        rules
            .rule(SourceOperation::Metadata, *id)
            .map_or(u8::MAX, |rule| rule.priority)
    });
    Ok(candidates)
}

pub(super) async fn providers(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    authenticate(&catalog, peer, &headers).await?;
    // The import UI needs only the enable flag, never the model or credentials.
    let ai_enabled: bool = sqlx::query_scalar("SELECT enabled FROM ai_settings WHERE id=1")
        .fetch_one(&catalog.database)
        .await?;
    Ok(no_store(serde_json::json!({
        "providers": plan(&catalog).await?, "ai_enabled": ai_enabled
    })))
}

pub(super) async fn lookup(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<SourceId>, PathRejection>,
    query: Result<Query<LookupQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Path(source) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    authenticate(&catalog, peer, &headers).await?;
    if ![&query.title, &query.artist].into_iter().all(|part| {
        !part.trim().is_empty()
            && part.chars().count() <= 200
            && !part.chars().any(char::is_control)
    }) {
        return Err(AuthFailure::Validation);
    }
    if !plan(&catalog).await?.contains(&source) {
        return Ok(no_store(serde_json::json!({"disabled": true})));
    }
    let result =
        tokio::time::timeout(Duration::from_secs(12), search_one(&catalog, source, query)).await;
    if !plan(&catalog).await?.contains(&source) {
        return Ok(no_store(serde_json::json!({"disabled": true})));
    }
    Ok(no_store(
        result
            .map_err(|_| AuthFailure::Unavailable)?
            .map_err(failure)?,
    ))
}

async fn search_one(
    catalog: &Catalog,
    source: SourceId,
    input: LookupQuery,
) -> Result<serde_json::Value, MetadataError> {
    if source == SourceId::Musicbrainz {
        let provider = catalog
            .metadata
            .as_ref()
            .ok_or(MetadataError::Unavailable)?;
        let result = provider
            .search_recordings(&input.title, Some(&input.artist), 0)
            .await?;
        if result.stale {
            return Err(MetadataError::Unavailable);
        }
        return Ok(
            serde_json::json!({"recordings": result.data.map(|page| page.recordings).unwrap_or_default()}),
        );
    }
    let query = DiscoveryQuery {
        q: Some(
            format!("{} {}", input.artist, input.title)
                .chars()
                .take(200)
                .collect(),
        ),
        scope: Scope::Recording,
        id: None,
        offset: 0,
    };
    let found = discovery::search_source(catalog, source, query).await?;
    Ok(serde_json::json!({"tracks": found.tracks, "partial": found.partial}))
}

pub(super) fn no_store(value: serde_json::Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

pub(super) fn source_of_recording(id: &str) -> SourceId {
    use meowwave_native_music::discovery_id::ScopedProvider;
    match DiscoveryEntity::Track.scoped(id) {
        Some(ScopedProvider::Bandcamp) => SourceId::Bandcamp,
        Some(ScopedProvider::Netease) => SourceId::Netease,
        Some(ScopedProvider::Monochrome) => SourceId::Monochrome,
        Some(ScopedProvider::Khinsider) => SourceId::Khinsider,
        None => SourceId::Deezer,
    }
}

pub(super) async fn require_source(
    db: &mut sqlx::SqliteConnection,
    source: SourceId,
) -> Result<(), AuthFailure> {
    if crate::source_policy::in_transaction(db)
        .await?
        .allows(SourceOperation::Metadata, source)
    {
        Ok(())
    } else {
        Err(AuthFailure::Unavailable)
    }
}

pub(super) async fn require_installed(
    catalog: &Catalog,
    source: SourceId,
) -> Result<(), AuthFailure> {
    if plan(catalog).await?.contains(&source) {
        Ok(())
    } else {
        Err(AuthFailure::Unavailable)
    }
}

#[cfg(test)]
mod tests;
