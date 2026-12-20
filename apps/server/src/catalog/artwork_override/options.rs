//! Clients choose a typed option, never a URL or provider ID.
use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};
use serde::Serialize;
use sqlx::SqliteConnection;

use super::super::artwork::{
    candidates::{Candidate, ReleaseEvidence},
    discovery::trusted_artist_url,
};
use super::{check_target, Choice, Kind, Selection, Target};
use crate::{
    auth::AuthFailure,
    metadata::identity::{Entity, ExternalKey},
};

#[derive(Serialize)]
pub(crate) struct OptionView {
    pub(crate) choice: Choice,
    pub(crate) variant: &'static str,
    pub(crate) max_pixels: u16,
    // Already validated against the exact Deezer artist or release link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) preview_url: Option<String>,
}

fn manual_selection(candidate: Candidate) -> Option<Selection> {
    let (choice, external_id, remote_url) = match candidate {
        Candidate::CaaEdition(id) => (Choice::CaaEdition, id.to_string(), None),
        Candidate::CaaGroup(id) => (Choice::CaaGroup, id.to_string(), None),
        Candidate::DeezerEdition { album, url } => (
            Choice::DeezerEdition,
            album.id().to_owned(),
            Some(url.to_string()),
        ),
        Candidate::NeteaseEdition { .. }
        | Candidate::BandcampEdition { .. }
        | Candidate::MonochromeEdition { .. }
        | Candidate::KhinsiderEdition(_) => return None,
    };
    Some(Selection {
        choice,
        external_id: Some(external_id),
        remote_url,
        asset_id: None,
    })
}

async fn artist(
    db: &mut SqliteConnection,
    target: Target,
    policy: &SourceSnapshot,
) -> Result<Option<Selection>, AuthFailure> {
    check_target(db, target).await?;
    if !policy.allows(SourceOperation::Artwork, SourceId::Deezer) {
        return Ok(None);
    }
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT discovery_id,artwork FROM discovery_artist_identities WHERE artist_id=?",
    )
    .bind(target.id.to_string())
    .fetch_optional(db)
    .await?;
    Ok(row.and_then(|(id, artwork)| {
        let artist = ExternalKey::deezer(Entity::Artist, &id)?;
        let url = trusted_artist_url(artwork.as_deref()?)?;
        Some(Selection {
            choice: Choice::DeezerArtist,
            external_id: Some(artist.id().to_owned()),
            remote_url: Some(url.to_string()),
            asset_id: None,
        })
    }))
}

pub(crate) async fn available(
    db: &mut SqliteConnection,
    target: Target,
    policy: &SourceSnapshot,
) -> Result<Vec<(OptionView, Selection)>, AuthFailure> {
    let choices: Vec<Selection> = match target.kind {
        Kind::Recording => Vec::new(),
        Kind::Artist => artist(db, target, policy).await?.into_iter().collect(),
        Kind::Release => ReleaseEvidence::load(db, &target.id.to_string())
            .await?
            .ordered(policy)
            .into_iter()
            .filter_map(manual_selection)
            .collect(),
    };
    Ok(choices
        .into_iter()
        .map(|s| {
            let view = OptionView {
                choice: s.choice,
                variant: "thumbnail",
                max_pixels: 256,
                preview_url: s.remote_url.clone(),
            };
            (view, s)
        })
        .collect())
}
