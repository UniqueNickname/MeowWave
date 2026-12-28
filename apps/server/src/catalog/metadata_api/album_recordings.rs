use super::*;
use std::collections::HashSet;

/// One authenticated, provider-verified release is the unit of work. Never accept
/// an arbitrary list of recording IDs or client-supplied metadata here.
pub(super) async fn import(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(album) = path.map_err(|_| AuthFailure::Validation)?;
    if !DiscoveryEntity::Album.valid(&album) {
        return Err(AuthFailure::Validation);
    }
    charge_import(&catalog, source, &headers).await?;
    let mut tracks = Vec::new();
    let mut offset = 0;
    loop {
        let page = Box::pin(discovery::resolve(
            &catalog,
            DiscoveryQuery {
                q: None,
                scope: Scope::Release,
                id: Some(album.clone()),
                offset,
            },
        ))
        .await
        .map_err(failure)?;
        if page.partial
            || tracks.len() + page.tracks.len() > 1000
            || page.tracks.iter().any(|row| {
                !DiscoveryEntity::Track.valid(&row.id)
                    || row.album.as_ref().is_none_or(|a| a.id != album)
            })
        {
            return Err(AuthFailure::Unavailable);
        }
        tracks.extend(page.tracks);
        let Some(next) = page.next_offset else { break };
        if next <= offset || next > 500 {
            return Err(AuthFailure::Unavailable);
        }
        offset = next;
    }
    if tracks.is_empty() {
        return Err(AuthFailure::ReleaseNotFound);
    }
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut imported = HashSet::new();
    let mut recordings = Vec::with_capacity(tracks.len());
    for track in tracks {
        let id = super::super::recommendation_artists::discovery_recording_id(&track.id);
        if imported.insert(id.clone()) {
            super::super::recommendation_artists::import_recording(&mut tx, track, now).await?;
        }
        let recording = super::super::resolve_track(&mut tx, &id)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        recordings.push(recording);
    }
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(recordings)).into_response())
}
