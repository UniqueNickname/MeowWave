use std::collections::HashMap;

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
        .push(track_select!("chain.requested, "))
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
