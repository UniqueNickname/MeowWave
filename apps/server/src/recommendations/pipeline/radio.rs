use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::models::SeedKind;

use super::{tags, Candidate};

pub(super) struct Neighborhood {
    pub(super) kind: SeedKind,
    pub(super) seed_id: String,
    pub(super) artists: Vec<String>,
    pub(super) neighbors: HashSet<String>,
    pub(super) external_tracks: Vec<String>,
    pub(super) tags: tags::Tags,
    pub(super) recording_tags: HashSet<String>,
    pub(super) control_scores: Option<super::embedding_scoring::ControlScores>,
}

impl Neighborhood {
    pub(super) async fn load(
        db: &mut SqliteConnection,
        kind: SeedKind,
        seed_id: &str,
    ) -> Result<Self, AuthFailure> {
        let artists: Vec<String> = match kind {
            SeedKind::Artist => vec![seed_id.to_owned()],
            SeedKind::Recording => {
                sqlx::query_scalar(
                    "SELECT artist_id FROM recommendation_credits
                 WHERE recording_id = ? AND role = 'credited' ORDER BY position",
                )
                .bind(seed_id)
                .fetch_all(&mut *db)
                .await?
            }
        };
        let ids = serde_json::to_string(&artists).map_err(|_| AuthFailure::Unavailable)?;
        let neighbors: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT r.related_artist_id FROM json_each(?) j
             JOIN recommendation_artist_relations r ON r.artist_id = j.value
             ORDER BY r.related_artist_id LIMIT 40",
        )
        .bind(&ids)
        .fetch_all(&mut *db)
        .await?;
        let external_tracks = if matches!(kind, SeedKind::Recording) {
            sqlx::query_scalar(
                "SELECT candidate_id FROM recommendation_track_relations
                 WHERE seed_id = ? ORDER BY position, candidate_id LIMIT 100",
            )
            .bind(seed_id)
            .fetch_all(&mut *db)
            .await?
        } else {
            Vec::new()
        };
        let tags = sqlx::query_as(
            "SELECT tag, max(weight) FROM (
                SELECT t.tag, t.weight FROM json_each(?) j JOIN artist_tags t ON t.artist_id = j.value
                UNION ALL SELECT tag, weight FROM recording_tags WHERE recording_id = ?
             ) GROUP BY tag ORDER BY max(weight) DESC, tag LIMIT 40",
        )
        .bind(&ids)
        .bind(matches!(kind, SeedKind::Recording).then_some(seed_id))
        .fetch_all(&mut *db).await?.into_iter().collect::<HashMap<String, f64>>();
        let recording_tags = if matches!(kind, SeedKind::Recording) {
            let keys: Vec<String> = sqlx::query_scalar(
                "SELECT tag FROM recording_tags WHERE recording_id=? AND weight>0
                 ORDER BY weight DESC, tag LIMIT 40",
            )
            .bind(seed_id)
            .fetch_all(db)
            .await?;
            keys.into_iter()
                .map(|tag| crate::catalog::search_key(&tag))
                .filter(|tag| !tag.is_empty())
                .collect()
        } else {
            HashSet::new()
        };
        Ok(Self {
            kind,
            seed_id: seed_id.to_owned(),
            artists,
            neighbors: neighbors.into_iter().collect(),
            external_tracks,
            tags,
            recording_tags,
            control_scores: None,
        })
    }

    pub(super) async fn recordings(
        &self,
        db: &mut SqliteConnection,
    ) -> Result<Vec<String>, AuthFailure> {
        let mut ids = Vec::new();
        if matches!(self.kind, SeedKind::Recording) {
            ids.push(self.seed_id.clone());
        }
        ids.extend(self.external_tracks.iter().cloned());
        ids.extend(artist_tracks(db, &self.artists, 100).await?);
        let mut related: Vec<_> = self.neighbors.iter().cloned().collect();
        related.sort();
        ids.extend(artist_tracks(db, &related, 200).await?);
        ids.extend(tags::neighbors(db, &self.artists, 200).await?);
        if matches!(self.kind, SeedKind::Recording) && !self.tags.is_empty() {
            let keys = self.tags.keys().collect::<Vec<_>>();
            let same_tags: Vec<String> = sqlx::query_scalar(
                "SELECT t.recording_id FROM json_each(?) j
                 JOIN recording_tags t ON t.tag = j.value
                 JOIN recordings r ON r.id = t.recording_id AND r.merged_to IS NULL
                 GROUP BY t.recording_id ORDER BY sum(t.weight) DESC, t.recording_id LIMIT 200",
            )
            .bind(serde_json::to_string(&keys).map_err(|_| AuthFailure::Unavailable)?)
            .fetch_all(&mut *db)
            .await?;
            ids.extend(same_tags);
        }
        Ok(ids)
    }

    pub(super) fn same_artist(&self, candidate: &Candidate) -> bool {
        candidate
            .artists
            .iter()
            .any(|artist| self.artists.contains(artist))
    }

    pub(super) fn has_relation(&self, candidate: &Candidate) -> bool {
        self.external_tracks.contains(&candidate.id)
            || candidate
                .artists
                .iter()
                .any(|artist| self.neighbors.contains(artist))
    }
}

pub(super) async fn artist_tracks(
    db: &mut SqliteConnection,
    artists: &[String],
    limit: i64,
) -> Result<Vec<String>, AuthFailure> {
    if artists.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "WITH tracks AS (
            SELECT c.recording_id, row_number() OVER (
                PARTITION BY c.artist_id ORDER BY r.added_at DESC, r.id
            ) AS position
            FROM json_each(?) j JOIN recommendation_credits c ON c.artist_id = j.value
            JOIN recordings r ON r.id = c.recording_id AND r.merged_to IS NULL
            WHERE c.role = 'credited'
         )
         SELECT recording_id FROM tracks GROUP BY recording_id
         ORDER BY min(position), recording_id LIMIT ?",
    )
    .bind(serde_json::to_string(artists).map_err(|_| AuthFailure::Unavailable)?)
    .bind(limit)
    .fetch_all(db)
    .await?)
}

/// A small release-stratified reference sample; not the three newest songs
/// from the same release. Participating credits remain owner-filtered.
pub(super) async fn artist_references(
    db: &mut SqliteConnection,
    artists: &[String],
    user: &str,
) -> Result<Vec<String>, AuthFailure> {
    if artists.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "WITH tracks AS MATERIALIZED (
            SELECT DISTINCT r.id, r.added_at
            FROM json_each(?1) j JOIN recommendation_credits c ON c.artist_id=j.value
            JOIN recordings r ON r.id=c.recording_id AND r.merged_to IS NULL
            WHERE c.role='credited' AND NOT EXISTS (
                SELECT 1 FROM recommendation_credits all_credits JOIN disliked_artists d
                    ON d.artist_id=all_credits.artist_id AND d.user_id=?2
                WHERE all_credits.recording_id=r.id AND all_credits.role='credited'
            )
            ORDER BY r.added_at DESC, r.id LIMIT 96
         ), releases_for_tracks AS (
            SELECT t.id, t.added_at, coalesce((
                SELECT rel.group_id FROM release_tracks rt JOIN releases rel ON rel.id=rt.release_id
                WHERE rt.recording_id=t.id ORDER BY rt.release_id LIMIT 1
            ), t.id) AS release_group FROM tracks t
         )
         SELECT id FROM releases_for_tracks ORDER BY row_number() OVER (
            PARTITION BY release_group ORDER BY added_at DESC, id
         ), added_at DESC, id LIMIT 24",
    )
    .bind(serde_json::to_string(artists).map_err(|_| AuthFailure::Unavailable)?)
    .bind(user)
    .fetch_all(db)
    .await?)
}
