use serde::Serialize;
use sqlx::{Sqlite, Transaction};

use crate::auth::AuthFailure;

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct Placement {
    pub(super) artist: Option<String>,
    pub(super) album: Option<String>,
    pub(super) release_date: Option<String>,
    pub(super) disc: Option<i64>,
    pub(super) track: Option<i64>,
    pub(super) artwork_url: Option<String>,
    pub(super) artist_artwork_url: Option<String>,
}

pub(super) async fn placement(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
    release: Option<&str>,
) -> Result<Placement, AuthFailure> {
    Ok(sqlx::query_as(
        "WITH chosen AS (
           SELECT rel.id, rel.title, rel.release_date, t.disc, t.position
           FROM releases rel JOIN release_groups g ON g.id = rel.group_id
           LEFT JOIN release_tracks t ON t.release_id = rel.id AND t.recording_id = ?1
           WHERE rel.id = ?2 OR (?2 IS NULL AND t.recording_id = ?1)
           ORDER BY CASE g.type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
                    rel.release_date IS NULL, rel.release_date, rel.id, t.disc, t.position LIMIT 1
         ), linked(id) AS (
           SELECT ?1 UNION SELECT recording_id FROM release_tracks WHERE release_id=?2
           UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to = linked.id
         ), observed AS (
           SELECT o.placement FROM storage_source_observations o
           JOIN recording_sources s ON s.id = o.source_id JOIN linked ON linked.id = s.recording_id
           WHERE o.placement IS NOT NULL AND (?2 IS NULL OR EXISTS (
             SELECT 1 FROM chosen c WHERE c.title=json_extract(o.placement,'$.album')
           ))
           ORDER BY (json_extract(o.placement,'$.artist') IS NULL),
                    (json_extract(o.placement,'$.album') IS NULL), o.observed_at DESC, s.id LIMIT 1
         ), resolved AS (SELECT coalesce(
           (SELECT a.name FROM chosen x JOIN release_credits c ON c.release_id=x.id
              JOIN artists a ON a.id=c.artist_id ORDER BY c.position LIMIT 1),
           (SELECT a.name FROM recording_credits c JOIN artists a ON a.id=c.artist_id
              WHERE c.recording_id=coalesce(?1,(SELECT recording_id FROM release_tracks
                 WHERE release_id=?2 ORDER BY disc,position LIMIT 1))
              ORDER BY c.position LIMIT 1),
           (SELECT json_extract(placement,'$.artist') FROM observed)
         ) AS artist,
         coalesce((SELECT title FROM chosen),
                  (SELECT json_extract(placement,'$.album') FROM observed),
                  (SELECT nullif(trim(json_extract(metadata,'$.album_title')),'')
                     FROM catalog_track_metadata WHERE recording_id=?1 AND ?2 IS NULL)) AS album,
         coalesce((SELECT release_date FROM chosen),
                  (SELECT json_extract(placement,'$.release_date') FROM observed)) AS release_date,
         coalesce((SELECT disc FROM chosen),
                  (SELECT json_extract(placement,'$.disc') FROM observed)) AS disc,
         coalesce((SELECT position FROM chosen),
                  (SELECT json_extract(placement,'$.track') FROM observed)) AS track)
         SELECT resolved.*,
           (SELECT json_extract(placement,'$.artwork_url') FROM observed
             WHERE json_extract(placement,'$.album') = resolved.album
               AND json_extract(placement,'$.artist') = resolved.artist) AS artwork_url,
           (SELECT json_extract(placement,'$.artist_artwork_url') FROM observed
             WHERE json_extract(placement,'$.artist') = resolved.artist) AS artist_artwork_url
         FROM resolved",
    )
    .bind(recording)
    .bind(release)
    .fetch_one(&mut **tx)
    .await?)
}
