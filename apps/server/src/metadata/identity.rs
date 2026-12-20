//! Scoped identifiers and search normalization. Only exact provider references
//! identify entities; text, duration and ISRC are evidence used for review.
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Provider {
    #[serde(rename = "musicbrainz")]
    MusicBrainz,
    Deezer,
    Spotify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Entity {
    Artist,
    Recording,
    ReleaseGroup,
    Release,
}

impl Entity {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Recording => "recording",
            Self::ReleaseGroup => "release_group",
            Self::Release => "release",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ExternalKey {
    provider: Provider,
    entity_type: Entity,
    external_id: String,
}

impl ExternalKey {
    pub(crate) fn musicbrainz(entity_type: Entity, id: Uuid) -> Self {
        Self {
            provider: Provider::MusicBrainz,
            entity_type,
            external_id: id.to_string(),
        }
    }

    pub(crate) fn spotify(entity_type: Entity, id: &str) -> Option<Self> {
        (id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())).then(|| Self {
            provider: Provider::Spotify,
            entity_type,
            external_id: id.to_owned(),
        })
    }

    pub(crate) fn deezer(entity_type: Entity, id: &str) -> Option<Self> {
        ((1..=20).contains(&id.len())
            && !id.starts_with('0')
            && id.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| Self {
            provider: Provider::Deezer,
            entity_type,
            external_id: id.to_owned(),
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.external_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_never_collide_across_entity_or_provider_and_preserve_base62_case() {
        assert_ne!(
            ExternalKey::deezer(Entity::Artist, "456"),
            ExternalKey::deezer(Entity::Recording, "456")
        );
        assert_ne!(
            ExternalKey::spotify(Entity::Recording, "ABCDEFGHIJKLMNOPQRSTUV"),
            ExternalKey::spotify(Entity::Recording, "abcdefghijklmnopqrstuv")
        );
        assert!(ExternalKey::deezer(Entity::Release, "00001").is_none());
        assert!(ExternalKey::spotify(Entity::Artist, "name").is_none());
        let key = ExternalKey::musicbrainz(Entity::ReleaseGroup, Uuid::nil());
        assert_eq!(
            serde_json::to_value(key).unwrap()["provider"],
            "musicbrainz"
        );
    }
}
