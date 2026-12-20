//! Resolve an already verified manual pointer without searching by title.
use super::*;
use crate::catalog::artwork_override::{self, Choice, Current, Kind, Target};

pub(super) async fn current(
    catalog: &Catalog,
    kind: Kind,
    id: Uuid,
) -> Result<Current, AuthFailure> {
    let mut db = catalog.database.acquire().await?;
    artwork_override::load(&mut db, Target { kind, id }).await
}

pub(super) async fn fetch(
    catalog: &Catalog,
    current: &Current,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    let Some(selection) = &current.selection else {
        return Ok(None);
    };
    match selection.choice {
        Choice::CaaEdition | Choice::CaaGroup => {
            let Some(id) = selection
                .external_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
            else {
                return Ok(None);
            };
            let candidate = if selection.choice == Choice::CaaEdition {
                candidates::Candidate::CaaEdition(id)
            } else {
                candidates::Candidate::CaaGroup(id)
            };
            candidate.fetch(catalog, account).await
        }
        Choice::DeezerEdition
        | Choice::DeezerArtist
        | Choice::BandcampArtist
        | Choice::MonochromeArtist
        | Choice::NeteaseArtist => {
            let Some(url) = selection.remote_url.as_deref() else {
                return Ok(None);
            };
            let allowed = if selection.choice == Choice::DeezerEdition {
                discovery::trusted_cover_url(url)
            } else {
                artwork_override::artist_url(selection.choice, url)
            };
            let Some(url) = allowed else {
                return Ok(None);
            };
            discovery::fetch_bound_cover(catalog, url, account).await
        }
        // Stored uploads are served directly from a Storage read ticket.
        Choice::Upload => Ok(None),
    }
}
