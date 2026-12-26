//! Explicit desktop-admin action: repeat metadata-only artist/release analysis.
use super::*;
use axum::extract::rejection::JsonRejection;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    artist_id: String,
}

pub(super) async fn analyze(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(Uuid::parse_str(&input.artist_id).is_ok()
        || crate::catalog::artist_identity_groups::artist_source(&input.artist_id).is_some())
    {
        return Err(AuthFailure::Validation);
    }
    let actor = {
        let mut tx = catalog.database.begin().await?;
        let (actor, _) = crate::auth::require_admin(&mut *tx, &headers).await?;
        tx.commit().await?;
        actor
    };
    consume_import(&catalog, actor)?;
    let result = Box::pin(discovery::import_artist::force(&catalog, &input.artist_id)).await?;
    Ok(import_lookup::no_store(result))
}
