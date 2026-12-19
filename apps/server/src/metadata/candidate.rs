//! Normalized, review-only evidence: keep original strings and provider
//! identity distinct from search keys, confidence and observation time.
use serde::Serialize;
use uuid::Uuid;

use super::{
    identity::{Entity, ExternalKey},
    resolver, Recording,
};

#[derive(Serialize)]
pub(crate) struct ReviewCandidate {
    mbid: Uuid,
    external_key: ExternalKey,
    score: f64,
    confidence: f64,
    observed_at: i64,
    title: String,
    title_key: String,
    duration_ms: Option<u64>,
    artists: Vec<String>,
    credits: Vec<Credit>,
    disambiguation: String,
    releases: Vec<Release>,
}

#[derive(Serialize)]
struct Credit {
    external_key: ExternalKey,
    name: String,
    aliases: Vec<String>,
}

#[derive(Serialize)]
struct Release {
    mbid: Uuid,
    title: String,
    external_key: ExternalKey,
}

impl ReviewCandidate {
    pub(crate) fn new(value: Recording, score: f64, observed_at: i64) -> Self {
        Self {
            mbid: value.id,
            external_key: ExternalKey::musicbrainz(Entity::Recording, value.id),
            score,
            confidence: score,
            observed_at,
            title_key: resolver::title_key(&value.title),
            title: value.title,
            duration_ms: value.length,
            artists: value
                .artist_credit
                .iter()
                .take(20)
                .map(|item| item.name.clone())
                .collect(),
            credits: value
                .artist_credit
                .into_iter()
                .take(20)
                .map(|item| Credit {
                    external_key: ExternalKey::musicbrainz(Entity::Artist, item.artist.id),
                    name: item.name,
                    aliases: item
                        .artist
                        .aliases
                        .into_iter()
                        .take(12)
                        .map(|alias| alias.name)
                        .collect(),
                })
                .collect(),
            disambiguation: value.disambiguation,
            releases: value
                .releases
                .into_iter()
                .take(10)
                .map(|item| Release {
                    mbid: item.id,
                    title: item.title,
                    external_key: ExternalKey::musicbrainz(Entity::Release, item.id),
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_metadata_keeps_multilingual_titles_and_scoped_provenance() {
        let id = Uuid::new_v4();
        let value = serde_json::from_value(serde_json::json!({
            "id":id,"title":"東京 (Official Audio)","length":12345,
            "artist-credit":[{"name":"Кот","artist":{"id":Uuid::new_v4(),"name":"Кот","aliases":[{"name":"Cat"}]}}],
            "releases":[{"id":Uuid::new_v4(),"title":"Original edition"},{"id":Uuid::new_v4(),"title":"Alternate edition"}]
        })).unwrap();
        let review = serde_json::to_value(ReviewCandidate::new(value, 0.87, 100)).unwrap();
        assert_eq!(review["title"], "東京 (Official Audio)");
        assert_eq!(review["title_key"], "東京");
        assert_eq!(review["external_key"]["external_id"], id.to_string());
        assert_eq!(review["confidence"], 0.87);
        assert_eq!(review["observed_at"], 100);
        assert_eq!(review["credits"][0]["aliases"][0], "Cat");
        assert_ne!(review["releases"][0]["mbid"], review["releases"][1]["mbid"]);
    }
}
