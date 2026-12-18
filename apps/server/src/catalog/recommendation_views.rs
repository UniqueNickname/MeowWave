use std::collections::HashMap;

use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{QueryBuilder, SqliteConnection};

use super::{releases, RecordingRow, Track};
use crate::auth::AuthFailure;

#[derive(sqlx::FromRow)]
struct RequestedTrack {
    requested: String,
    #[sqlx(flatten)]
    track: RecordingRow,
}

pub(crate) async fn recommendation_tracks(
    db: &mut SqliteConnection,
    ids: &[&str],
) -> Result<HashMap<String, Track>, AuthFailure> {
    let input = serde_json::to_string(ids).map_err(|_| AuthFailure::Unavailable)?;
    let mut query = QueryBuilder::new(
        "WITH RECURSIVE chain(requested, current) AS (SELECT value, value FROM json_each(",
    );
    query.push_bind(input).push(
        ") UNION SELECT chain.requested, r.merged_to FROM chain JOIN recordings r ON r.id = chain.current
           WHERE r.merged_to IS NOT NULL) ",
    );
    query
        .push(super::track_query::SELECT_REQUESTED_TRACK)
        .push(" JOIN chain ON chain.current = r.id WHERE r.merged_to IS NULL");
    query
        .build_query_as::<RequestedTrack>()
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| Ok((row.requested, Track::try_from(row.track)?)))
        .collect()
}

pub(crate) async fn recommendation_release_cards(
    db: &mut SqliteConnection,
    ids: &[&str],
) -> Result<HashMap<String, Value>, AuthFailure> {
    let input = serde_json::to_string(ids).map_err(|_| AuthFailure::Unavailable)?;
    let mut query = QueryBuilder::new(releases::SELECT_RELEASE);
    query
        .push(" WHERE r.id IN (SELECT value FROM json_each(")
        .push_bind(input)
        .push("))");
    query
        .build_query_as::<releases::ReleaseRow>()
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|row| {
            let release = releases::Release::try_from(row)?;
            Ok((release.id.to_string(), json!(release)))
        })
        .collect()
}

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct RecommendationDisplay {
    #[serde(skip)]
    recording_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    album_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    artwork_url: Option<String>,
}

pub(crate) async fn recommendation_display(
    db: &mut SqliteConnection,
    ids_json: &str,
) -> Result<HashMap<String, RecommendationDisplay>, AuthFailure> {
    let rows: Vec<RecommendationDisplay> = sqlx::query_as(
        "SELECT p.recording_id,
                json_extract(p.metadata, '$.album_title') AS album_title,
                coalesce(nullif(json_extract(p.metadata, '$.artwork_url'), ''), a.artwork)
                AS artwork_url
         FROM json_each(?) j JOIN catalog_track_metadata p ON p.recording_id=j.value
         LEFT JOIN discovery_album_identities a
                ON a.discovery_id=json_extract(p.metadata, '$.discovery_album_id')",
    )
    .bind(ids_json)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .filter(|row| row.album_title.is_some() || row.artwork_url.is_some())
        .map(|row| (row.recording_id.clone(), row))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn reuses_only_the_cover_linked_by_exact_provider_album_id() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE catalog_track_metadata(recording_id TEXT, metadata TEXT);
             CREATE TABLE discovery_album_identities(discovery_id TEXT, artwork TEXT);
             INSERT INTO discovery_album_identities VALUES
                 ('42', 'https://cdn-images.dzcdn.net/images/cover/exact.jpg');
             INSERT INTO catalog_track_metadata VALUES
                 ('late-track', '{\"discovery_album_id\":\"42\",\"album_title\":\"Same name\"}'),
                 ('other-track', '{\"discovery_album_id\":\"43\",\"album_title\":\"Same name\"}'),
                 ('known-track', '{\"discovery_album_id\":\"42\",\"artwork_url\":\"https://cdn-images.dzcdn.net/images/cover/known.jpg\"}');",
        )
        .execute(&mut db)
        .await
        .unwrap();
        let display =
            recommendation_display(&mut db, r#"["late-track","other-track","known-track"]"#)
                .await
                .unwrap();
        assert!(display["late-track"]
            .artwork_url
            .as_ref()
            .unwrap()
            .ends_with("/exact.jpg"));
        assert!(display["other-track"].artwork_url.is_none());
        assert!(display["known-track"]
            .artwork_url
            .as_ref()
            .unwrap()
            .ends_with("/known.jpg"));
    }
}
