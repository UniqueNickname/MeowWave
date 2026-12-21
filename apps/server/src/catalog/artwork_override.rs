//! A manual choice belongs to a canonical entity, not a title, and remains
//! independent of refreshes of the automatically observed catalogue.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

mod options;
pub(crate) use options::{artist_choices, artist_url, available, OptionView};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Artist,
    Release,
    Recording,
}

impl Kind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    pub(crate) kind: Kind,
    pub(crate) id: Uuid,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Choice {
    CaaEdition,
    CaaGroup,
    DeezerEdition,
    DeezerArtist,
    BandcampArtist,
    MonochromeArtist,
    NeteaseArtist,
    Upload,
}

impl Choice {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::CaaEdition => "caa_edition",
            Self::CaaGroup => "caa_group",
            Self::DeezerEdition => "deezer_edition",
            Self::DeezerArtist => "deezer_artist",
            Self::BandcampArtist => "bandcamp_artist",
            Self::MonochromeArtist => "monochrome_artist",
            Self::NeteaseArtist => "netease_artist",
            Self::Upload => "upload",
        }
    }

    pub(crate) fn read(value: &str) -> Result<Self, AuthFailure> {
        match value {
            "caa_edition" => Ok(Self::CaaEdition),
            "caa_group" => Ok(Self::CaaGroup),
            "deezer_edition" => Ok(Self::DeezerEdition),
            "deezer_artist" => Ok(Self::DeezerArtist),
            "bandcamp_artist" => Ok(Self::BandcampArtist),
            "monochrome_artist" => Ok(Self::MonochromeArtist),
            "netease_artist" => Ok(Self::NeteaseArtist),
            "upload" => Ok(Self::Upload),
            _ => Err(AuthFailure::Unavailable),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selection {
    pub(crate) choice: Choice,
    pub(crate) external_id: Option<String>,
    pub(crate) remote_url: Option<String>,
    pub(crate) asset_id: Option<String>,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Current {
    pub(crate) revision: i64,
    pub(crate) locked: bool,
    pub(crate) selection: Option<Selection>,
}

#[derive(sqlx::FromRow)]
struct Row {
    revision: i64,
    locked: bool,
    source: Option<String>,
    external_id: Option<String>,
    remote_url: Option<String>,
    asset_id: Option<String>,
}

pub(crate) async fn check_target(
    db: &mut SqliteConnection,
    target: Target,
) -> Result<(), AuthFailure> {
    let sql = match target.kind {
        Kind::Artist => "SELECT EXISTS(SELECT 1 FROM artists WHERE id=?)",
        Kind::Release => "SELECT EXISTS(SELECT 1 FROM releases WHERE id=?)",
        Kind::Recording => {
            "SELECT EXISTS(SELECT 1 FROM recordings WHERE id=? AND merged_to IS NULL)"
        }
    };
    let exists: bool = sqlx::query_scalar(sql)
        .bind(target.id.to_string())
        .fetch_one(db)
        .await?;
    if exists {
        Ok(())
    } else {
        Err(match target.kind {
            Kind::Artist => AuthFailure::ArtistNotFound,
            Kind::Release => AuthFailure::ReleaseNotFound,
            Kind::Recording => AuthFailure::TrackNotFound,
        })
    }
}

pub(crate) async fn load(
    db: &mut SqliteConnection,
    target: Target,
) -> Result<Current, AuthFailure> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT revision, locked, source, external_id, remote_url, asset_id
         FROM catalog_artwork_overrides WHERE entity_kind=? AND entity_id=?",
    )
    .bind(target.kind.as_str())
    .bind(target.id.to_string())
    .fetch_optional(db)
    .await?;
    let Some(row) = row else {
        return Ok(Current::default());
    };
    let selection = row
        .source
        .map(|source| {
            Ok::<_, AuthFailure>(Selection {
                choice: Choice::read(&source)?,
                external_id: row.external_id,
                remote_url: row.remote_url,
                asset_id: row.asset_id,
            })
        })
        .transpose()?;
    Ok(Current {
        revision: row.revision,
        locked: row.locked,
        selection,
    })
}

/// Called in a write transaction only after authenticating the actor and
/// resolving any provider selection or uploaded asset to this exact target.
pub(crate) async fn replace(
    db: &mut SqliteConnection,
    target: Target,
    expected: i64,
    locked: bool,
    selection: Option<&Selection>,
) -> Result<i64, AuthFailure> {
    check_target(db, target).await?;
    if load(db, target).await?.revision != expected {
        return Err(AuthFailure::SyncConflict);
    }
    let id = target.id.to_string();
    let revision = expected.checked_add(1).ok_or(AuthFailure::SyncConflict)?;
    if let Some(asset_id) = selection.and_then(|s| s.asset_id.as_deref()) {
        let linked: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM artwork_assets WHERE id=?3
             AND ((?1='artist' AND artist_id=?2) OR (?1='release' AND release_id=?2) OR (?1='recording' AND recording_id=?2)))",
        )
        .bind(target.kind.as_str())
        .bind(&id)
        .bind(asset_id)
        .fetch_one(&mut *db)
        .await?;
        if !linked {
            return Err(AuthFailure::Validation);
        }
    }
    sqlx::query(
        "INSERT INTO catalog_artwork_overrides
         (entity_kind,entity_id,artist_id,release_id,recording_id,source,external_id,remote_url,asset_id,locked,revision)
         VALUES (?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(entity_kind,entity_id) DO UPDATE SET
           source=excluded.source,external_id=excluded.external_id,remote_url=excluded.remote_url,
           asset_id=excluded.asset_id,locked=excluded.locked,revision=excluded.revision",
    )
    .bind(target.kind.as_str())
    .bind(&id)
    .bind((target.kind == Kind::Artist).then_some(&id))
    .bind((target.kind == Kind::Release).then_some(&id))
    .bind((target.kind == Kind::Recording).then_some(&id))
    .bind(selection.map(|s| s.choice.as_str()))
    .bind(selection.and_then(|s| s.external_id.as_deref()))
    .bind(selection.and_then(|s| s.remote_url.as_deref()))
    .bind(selection.and_then(|s| s.asset_id.as_deref()))
    .bind(locked)
    .bind(revision)
    .execute(db)
    .await?;
    Ok(revision)
}

#[cfg(test)]
mod tests;
