//! Field-level edits and locks for canonical recordings. No identity binding.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::{projection, proposals::valid_label, search_key};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Field {
    Title,
    DurationMs,
    VersionKind,
    Explicit,
}

impl Field {
    fn key(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::DurationMs => "duration_ms",
            Self::VersionKind => "version_kind",
            Self::Explicit => "explicit",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Edit {
    SetTitle { value: String },
    SetDurationMs { value: i64 },
    SetVersionKind { value: String },
    SetExplicit { value: bool },
    Unlock { field: Field },
}

#[derive(Serialize, sqlx::FromRow)]
struct Lock {
    field: String,
    revision: i64,
}

#[derive(Serialize)]
pub(crate) struct State {
    revision: i64,
    locks: Vec<Lock>,
}

pub(crate) async fn read(db: &mut SqliteConnection, id: &str) -> Result<State, AuthFailure> {
    let revision =
        sqlx::query_scalar("SELECT revision FROM recordings WHERE id=? AND merged_to IS NULL")
            .bind(id)
            .fetch_optional(&mut *db)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
    let locks = sqlx::query_as(
        "SELECT field,revision FROM recording_metadata_locks WHERE recording_id=? ORDER BY field",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    Ok(State { revision, locks })
}

pub(crate) async fn apply(
    db: &mut SqliteConnection,
    id: &str,
    expected: i64,
    edit: Edit,
    actor: &str,
    now: i64,
) -> Result<State, AuthFailure> {
    let archived: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_catalog_entities WHERE kind='recording'
          AND entity_id=? AND archived_at IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if archived {
        return Err(AuthFailure::SyncConflict);
    }
    let state = read(db, id).await?;
    if expected != state.revision {
        return Err(AuthFailure::SyncConflict);
    }
    let (field, value): (Field, Value) = match edit {
        Edit::SetTitle { value } if valid_label(&value, 300) => {
            sqlx::query("UPDATE recordings SET title=?,sort_key=? WHERE id=?")
                .bind(&value)
                .bind(search_key(&value))
                .bind(id)
                .execute(&mut *db)
                .await?;
            (Field::Title, json!(value))
        }
        Edit::SetDurationMs { value } if (1..=86_400_000).contains(&value) => {
            sqlx::query("UPDATE recordings SET duration_ms=? WHERE id=?")
                .bind(value)
                .bind(id)
                .execute(&mut *db)
                .await?;
            (Field::DurationMs, json!(value))
        }
        Edit::SetVersionKind { value } if valid_label(&value, 64) => {
            sqlx::query("UPDATE recordings SET version_kind=? WHERE id=?")
                .bind(&value)
                .bind(id)
                .execute(&mut *db)
                .await?;
            (Field::VersionKind, json!(value))
        }
        Edit::SetExplicit { value } => {
            sqlx::query("UPDATE recordings SET explicit=? WHERE id=?")
                .bind(value)
                .bind(id)
                .execute(&mut *db)
                .await?;
            (Field::Explicit, json!(value))
        }
        Edit::Unlock { field } => {
            let removed = sqlx::query(
                "DELETE FROM recording_metadata_locks WHERE recording_id=? AND field=?",
            )
            .bind(id)
            .bind(field.key())
            .execute(&mut *db)
            .await?
            .rows_affected();
            if removed == 0 {
                return Ok(state);
            }
            projection::publish_update(db, id, now).await?;
            return read(db, id).await;
        }
        _ => return Err(AuthFailure::Validation),
    };
    let revision = expected.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO recording_metadata_locks(recording_id,field,revision) VALUES(?,?,?)
         ON CONFLICT(recording_id,field) DO UPDATE SET revision=excluded.revision",
    )
    .bind(id)
    .bind(field.key())
    .bind(revision)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at,locked_by)
         VALUES(?,'recording',?,?,?,'manual_override',1,?,?)",
    ).bind(Uuid::new_v4().to_string()).bind(id).bind(field.key()).bind(value.to_string())
        .bind(now).bind(actor).execute(&mut *db).await?;
    projection::publish_update(db, id, now).await?;
    read(db, id).await
}
