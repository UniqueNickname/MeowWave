use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Artist,
    Release,
    Recording,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    kind: Kind,
    id: Uuid,
}

impl Target {
    pub(in crate::library::catalog::artwork) fn artist(id: Uuid) -> Self {
        Self {
            kind: Kind::Artist,
            id,
        }
    }

    pub(in crate::library::catalog::artwork) fn release(id: Uuid) -> Self {
        Self {
            kind: Kind::Release,
            id,
        }
    }

    pub(in crate::library::catalog::artwork) fn recording(id: Uuid) -> Self {
        Self {
            kind: Kind::Recording,
            id,
        }
    }

    pub(super) fn path(self) -> String {
        let kind = match self.kind {
            Kind::Artist => "artist",
            Kind::Release => "release",
            Kind::Recording => "recording",
        };
        format!("v1/admin/artwork/{kind}/{}", self.id)
    }

    pub(super) fn cache(self) -> String {
        let kind = match self.kind {
            Kind::Artist => "artists",
            Kind::Release => "releases",
            Kind::Recording => "recordings",
        };
        format!("manual/{kind}/{}", self.id)
    }

    pub(super) fn preview_path(self) -> String {
        match self.kind {
            Kind::Artist => format!("v1/catalog/artists/{}/artwork", self.id),
            Kind::Release => format!("v1/catalog/releases/{}/artwork-override", self.id),
            Kind::Recording => format!("v1/catalog/recordings/{}/artwork", self.id),
        }
    }
}
