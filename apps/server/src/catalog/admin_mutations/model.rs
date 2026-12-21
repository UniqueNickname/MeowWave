use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::super::{proposals::valid_label, release_import::date, search_key};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Artist,
    ReleaseGroup,
    Release,
    Recording,
}

impl Kind {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::ReleaseGroup => "release_group",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }

    pub(super) fn missing(self) -> AuthFailure {
        match self {
            Self::Artist => AuthFailure::ArtistNotFound,
            Self::Release | Self::ReleaseGroup => AuthFailure::ReleaseNotFound,
            Self::Recording => AuthFailure::TrackNotFound,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Entity {
    Artist {
        name: String,
        country: Option<String>,
        display_name: Option<String>,
        biography: Option<String>,
        language: Option<String>,
        #[serde(default)]
        aliases: Vec<String>,
    },
    ReleaseGroup {
        title: String,
        release_type: ReleaseType,
        first_date: Option<String>,
        aliases: Option<Vec<String>>,
    },
    Release {
        group_id: Uuid,
        title: String,
        release_date: Option<String>,
        territory: Option<String>,
        credits: Option<Vec<ReleaseCredit>>,
        tracks: Option<Vec<ReleaseTrack>>,
        details: Option<ReleaseDetails>,
    },
    Recording {
        title: String,
        duration_ms: Option<i64>,
        version_kind: String,
        explicit: Option<bool>,
        credits: Option<Vec<RecordingCredit>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        aliases: Option<Vec<String>>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReleaseType {
    Single,
    Ep,
    Album,
    Other,
    Compilation,
}

impl ReleaseType {
    pub(super) fn key(&self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Ep => "ep",
            Self::Album | Self::Compilation => "album",
            Self::Other => "other",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseDetails {
    pub(super) label: Option<String>,
    pub(super) aliases: Vec<String>,
}

fn valid_aliases(aliases: &[String]) -> bool {
    let mut seen = HashSet::new();
    aliases.len() <= 50
        && aliases
            .iter()
            .all(|a| valid_label(a, 300) && seen.insert(search_key(a)))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseCredit {
    pub(super) artist_id: Uuid,
    pub(super) credited_name: String,
    pub(super) joinphrase: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordingCredit {
    pub(super) artist_id: Uuid,
    pub(super) role: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseTrack {
    pub(super) disc: u16,
    pub(super) position: u16,
    pub(super) recording_id: Uuid,
}

pub(super) fn calendar(value: Option<&str>) -> Result<(Option<String>, &'static str), AuthFailure> {
    let result = date(value);
    if value.is_some() && result.0.is_none() {
        return Err(AuthFailure::Validation);
    }
    Ok(result)
}

fn area(value: Option<&str>) -> bool {
    value.is_none_or(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_uppercase()))
}

fn language_tag(value: &str) -> bool {
    let Some((first, rest)) = value.split_once('-') else {
        return (2..=3).contains(&value.len()) && value.bytes().all(|c| c.is_ascii_alphabetic());
    };
    value.len() <= 24
        && (2..=3).contains(&first.len())
        && first.bytes().all(|c| c.is_ascii_alphabetic())
        && rest.split('-').all(|segment| {
            (2..=8).contains(&segment.len()) && segment.bytes().all(|c| c.is_ascii_alphanumeric())
        })
}

impl Entity {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Artist { .. } => Kind::Artist,
            Self::ReleaseGroup { .. } => Kind::ReleaseGroup,
            Self::Release { .. } => Kind::Release,
            Self::Recording { .. } => Kind::Recording,
        }
    }

    pub(super) fn validate(&self, create: bool) -> Result<(), AuthFailure> {
        let valid = match self {
            Self::Artist {
                name,
                country,
                aliases,
                display_name,
                biography,
                language,
            } => {
                valid_label(name, 300)
                    && area(country.as_deref())
                    && display_name.as_ref().is_none_or(|v| valid_label(v, 300))
                    && biography.as_ref().is_none_or(|v| {
                        !v.trim().is_empty()
                            && v.chars().count() <= 4000
                            && v.chars().all(|c| !c.is_control() || c == '\n' || c == '\r')
                    })
                    && language.as_ref().is_none_or(|v| language_tag(v))
                    && valid_aliases(aliases)
            }
            Self::ReleaseGroup {
                title,
                first_date,
                aliases,
                ..
            } => {
                valid_label(title, 300)
                    && calendar(first_date.as_deref()).is_ok()
                    && aliases.as_deref().is_none_or(valid_aliases)
            }
            Self::Release {
                title,
                release_date,
                territory,
                credits,
                tracks,
                details,
                ..
            } => {
                let mut positions = HashSet::new();
                valid_label(title, 300)
                    && calendar(release_date.as_deref()).is_ok()
                    && area(territory.as_deref())
                    && details.as_ref().is_none_or(|d| {
                        d.label.as_deref().is_none_or(|v| valid_label(v, 300))
                            && valid_aliases(&d.aliases)
                    })
                    && credits.as_ref().is_none_or(|rows| {
                        rows.len() <= 50
                            && rows.iter().all(|r| {
                                valid_label(&r.credited_name, 300)
                                    && r.joinphrase.chars().count() <= 32
                                    && !r.joinphrase.chars().any(char::is_control)
                            })
                    })
                    && tracks.as_ref().is_none_or(|rows| {
                        rows.len() <= 500
                            && rows.iter().all(|r| {
                                r.disc > 0
                                    && r.position > 0
                                    && positions.insert((r.disc, r.position))
                            })
                    })
            }
            Self::Recording {
                title,
                duration_ms,
                version_kind,
                credits,
                aliases,
                ..
            } => {
                valid_label(title, 300)
                    && aliases.as_deref().is_none_or(valid_aliases)
                    && duration_ms.is_none_or(|ms| (1..=86_400_000).contains(&ms))
                    && valid_label(version_kind, 64)
                    && (!create || credits.as_ref().is_some_and(|rows| !rows.is_empty()))
                    && credits.as_ref().is_none_or(|rows| {
                        !rows.is_empty()
                            && rows.len() <= 50
                            && rows.iter().all(|r| valid_label(&r.role, 64))
                    })
            }
        };
        if !valid {
            return Err(AuthFailure::Validation);
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Command {
    Create {
        entity: Entity,
    },
    Update {
        id: Uuid,
        expected_revision: String,
        entity: Entity,
    },
    SaveAlbum {
        group: Option<Entity>,
        current_group: Option<super::album::Expected>,
        edition: Box<super::album::Edition>,
        current_edition: Option<super::album::Expected>,
    },
    SaveRecording {
        recording: Box<super::recording::RecordingDraft>,
        current_recording: Option<super::album::Expected>,
        #[serde(default)]
        placements: Vec<super::recording::PlacementDraft>,
    },
    Deactivate {
        plan_id: Uuid,
    },
}
