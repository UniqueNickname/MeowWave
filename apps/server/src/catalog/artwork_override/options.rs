//! Clients choose a typed option, never a URL or provider ID.
use meowwave_native_music::{
    discovery_id::{Entity, ScopedProvider},
    provider_registry::central::{SourceId, SourceOperation, SourceSnapshot},
};
use serde::Serialize;
use sqlx::SqliteConnection;

use super::super::artwork::{
    candidates::{Candidate, ReleaseEvidence},
    discovery::trusted_artist_url,
};
use super::{check_target, Choice, Kind, Selection, Target};
use crate::auth::AuthFailure;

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

pub(crate) fn artist_url(choice: Choice, url: &str) -> Option<reqwest::Url> {
    match choice {
        Choice::DeezerArtist => trusted_artist_url(url),
        Choice::BandcampArtist => meowwave_native_music::bandcamp_artwork::cover_url(url),
        Choice::MonochromeArtist => meowwave_native_music::monochrome_artwork::cover_url(url),
        Choice::NeteaseArtist => meowwave_native_music::netease_artwork::cover_url(url),
        _ => None,
    }
}

pub(crate) async fn artist_choices(
    db: &mut SqliteConnection,
    target: Target,
    policy: &SourceSnapshot,
) -> Result<Vec<Selection>, AuthFailure> {
    check_target(db, target).await?;
    let root = super::super::artist_identity_groups::canonical(db, &target.id.to_string()).await?;
    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT d.discovery_id,d.artwork,
                 (SELECT json_extract(j.value,'$.artwork') FROM json_each(s.payload,'$.artists') j
                  WHERE json_extract(j.value,'$.id')=d.discovery_id LIMIT 1)
         FROM canonical_discovery_artist_identities d
         LEFT JOIN artist_identity_page_snapshots s ON s.discovery_id=d.discovery_id
         WHERE d.artist_id=? ORDER BY d.discovery_id LIMIT 12",
    )
    .bind(root.unwrap_or_else(|| target.id.to_string()))
    .fetch_all(db)
    .await?;
    let mut ranked = Vec::new();
    for (id, old, observed) in rows {
        let (source, choice) = match Entity::Artist.scoped(&id) {
            Some(ScopedProvider::Bandcamp) => (SourceId::Bandcamp, Choice::BandcampArtist),
            Some(ScopedProvider::Monochrome) => (SourceId::Monochrome, Choice::MonochromeArtist),
            Some(ScopedProvider::Netease) => (SourceId::Netease, Choice::NeteaseArtist),
            None if Entity::Artist.valid(&id) => (SourceId::Deezer, Choice::DeezerArtist),
            _ => continue,
        };
        if !policy.allows(SourceOperation::Artwork, source) {
            continue;
        }
        let (Some(rule), Some(url)) = (
            policy.rule(SourceOperation::Artwork, source),
            observed
                .iter()
                .chain(&old)
                .find_map(|value| artist_url(choice, value)),
        ) else {
            continue;
        };
        ranked.push((
            rule.priority,
            Selection {
                choice,
                external_id: Some(id),
                remote_url: Some(url.to_string()),
                asset_id: None,
            },
        ));
    }
    ranked.sort_by_key(|(priority, _)| *priority);
    let mut seen = std::collections::HashSet::new();
    Ok(ranked
        .into_iter()
        .map(|(_, item)| item)
        .filter(|item| seen.insert(item.remote_url.clone()))
        .collect())
}

pub(crate) async fn available(
    db: &mut SqliteConnection,
    target: Target,
    policy: &SourceSnapshot,
) -> Result<Vec<(OptionView, Selection)>, AuthFailure> {
    let choices: Vec<Selection> = match target.kind {
        Kind::Recording => Vec::new(),
        Kind::Artist => artist_choices(db, target, policy).await?,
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
