use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug)]
pub(crate) enum CollectionKind {
    DailyMix,
    WeeklyReleases,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
}

impl CollectionKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::DailyMix => "daily_mix",
            Self::WeeklyReleases => "weekly_releases",
            Self::Thematic => "thematic",
            Self::Acoustic => "acoustic",
            Self::Discovery => "discovery",
            Self::Forgotten => "forgotten",
        }
    }
}

impl std::str::FromStr for CollectionKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "daily_mix" => Ok(Self::DailyMix),
            "weekly_releases" => Ok(Self::WeeklyReleases),
            "thematic" => Ok(Self::Thematic),
            "acoustic" => Ok(Self::Acoustic),
            "discovery" => Ok(Self::Discovery),
            "forgotten" => Ok(Self::Forgotten),
            _ => Err(()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollectionPage {
    pub(crate) cursor: Option<String>,
    pub(crate) limit: Option<u16>,
    pub(crate) kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PageQuery {
    pub(crate) cursor: Option<String>,
    pub(crate) limit: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollectionItemQuery {
    pub(crate) cursor: Option<String>,
    pub(crate) limit: Option<u16>,
    pub(crate) view: Option<CollectionItemView>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CollectionItemView {
    Home,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StreamKind {
    Wave,
    Radio,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SeedKind {
    Recording,
    Artist,
}

impl SeedKind {
    pub(crate) fn from_storage(kind: &str) -> Self {
        if kind == "artist" {
            Self::Artist
        } else {
            Self::Recording
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Artist => "artist",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StreamCreate {
    pub(crate) kind: StreamKind,
    pub(crate) seed_kind: Option<SeedKind>,
    pub(crate) seed_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) seed_discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) seed_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) refresh_radio: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StreamNext {
    pub(crate) expected_revision: i64,
    pub(crate) count: u16,
}
