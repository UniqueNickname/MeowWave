//! Opt-in release projections for snapshots and incremental catalogue sync.
use serde::Serialize;
use sqlx::{QueryBuilder, SqliteConnection};

use super::releases::{Release, ReleaseRow, SELECT_RELEASE};
use crate::auth::AuthFailure;

#[derive(Serialize, sqlx::FromRow)]
struct Placement {
    disc: i64,
    position: i64,
    recording_id: String,
    title: Option<String>,
    number: Option<String>,
}

#[derive(Serialize)]
struct Projection {
    release: Release,
    tracks: Vec<Placement>,
}

pub(crate) async fn payload(db: &mut SqliteConnection, id: &str) -> Result<String, AuthFailure> {
    let release = QueryBuilder::new(SELECT_RELEASE)
        .push(" WHERE r.id = ")
        .push_bind(id)
        .build_query_as::<ReleaseRow>()
        .fetch_optional(&mut *db)
        .await?
        .ok_or(AuthFailure::ReleaseNotFound)?;
    let tracks: Vec<Placement> = sqlx::query_as(
        "SELECT rt.disc,rt.position,rt.recording_id,m.title,m.number
         FROM release_tracks rt LEFT JOIN release_track_metadata m
         ON (rt.release_id,rt.disc,rt.position)=(m.release_id,m.disc,m.position)
         WHERE rt.release_id=? ORDER BY rt.disc,rt.position LIMIT 501",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    if tracks.len() > 500 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    let projection = Projection {
        release: Release::try_from(release)?,
        tracks,
    };
    let body = serde_json::to_string(&projection).map_err(|_| AuthFailure::Unavailable)?;
    if body.len() > 512 * 1024 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    Ok(body)
}

pub(super) async fn publish(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let body = payload(db, id).await?;
    sqlx::query(
        "INSERT INTO change_log (scope,kind,entity_key,version,payload,operation,created_at)
        SELECT 'catalog','release',id,revision,?,'upsert',? FROM releases WHERE id=?",
    )
    .bind(body)
    .bind(now)
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}
