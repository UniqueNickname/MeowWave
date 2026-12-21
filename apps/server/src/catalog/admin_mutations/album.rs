//! Apply group and edition changes as a single catalog mutation.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::{
    super::search_key,
    model::{ReleaseCredit, ReleaseDetails, ReleaseTrack},
    state, write, Entity, Kind,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Expected {
    pub(super) id: Uuid,
    pub(super) revision: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edition {
    title: String,
    release_date: Option<String>,
    territory: Option<String>,
    details: Option<ReleaseDetails>,
    credits: Option<Vec<ReleaseCredit>>,
    tracks: Option<Vec<ReleaseTrack>>,
}

pub(crate) async fn save_album(
    db: &mut SqliteConnection,
    group: Option<Entity>,
    current_group: Option<Expected>,
    edition: Edition,
    current_edition: Option<Expected>,
    actor: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    if let Some(existing) = &current_edition {
        let current = state::current(db, Kind::Release, existing.id, &existing.revision).await?;
        if current_group.as_ref().map(|g| g.id.to_string()).as_deref()
            != current["entity"]["group_id"].as_str()
        {
            return Err(AuthFailure::SyncConflict);
        }
    } else if edition.credits.as_ref().is_none_or(Vec::is_empty) {
        return Err(AuthFailure::Validation);
    }
    let group_id = match (group, current_group) {
        (Some(entity @ Entity::ReleaseGroup { .. }), current) => {
            let view =
                write::apply(db, current.map(|x| (x.id, x.revision)), entity, actor, now).await?;
            view["id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or(AuthFailure::Unavailable)?
        }
        (None, Some(existing)) => {
            state::current(db, Kind::ReleaseGroup, existing.id, &existing.revision).await?;
            existing.id
        }
        _ => return Err(AuthFailure::Validation),
    };
    let entity = Entity::Release {
        group_id,
        title: edition.title,
        release_date: edition.release_date,
        territory: edition.territory,
        details: edition.details,
        credits: edition.credits,
        tracks: edition.tracks,
    };
    // A group update publishes its dependent editions; check the original revision
    // above, then use the revision produced by that change within this transaction.
    let current = match current_edition {
        Some(x) => {
            let fresh = state::read(db, Kind::Release, x.id).await?;
            Some((
                x.id,
                fresh["revision"]
                    .as_str()
                    .ok_or(AuthFailure::Unavailable)?
                    .to_owned(),
            ))
        }
        None => None,
    };
    write::apply(db, current, entity, actor, now).await
}

pub(super) async fn write_aliases(
    db: &mut SqliteConnection,
    kind: Kind,
    id: &str,
    aliases: &[String],
) -> Result<(), AuthFailure> {
    sqlx::query("DELETE FROM names WHERE kind=? AND entity_id=? AND name_kind='alias' AND origin='manual_override'")
        .bind(kind.key()).bind(id).execute(&mut *db).await?;
    for alias in aliases {
        sqlx::query(
            "INSERT INTO names(id,kind,entity_id,value,search_key,name_kind,origin)
            VALUES(?,?,?,?,?,'alias','manual_override')
            ON CONFLICT(kind,entity_id,search_key,name_kind) DO NOTHING",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(kind.key())
        .bind(id)
        .bind(alias)
        .bind(search_key(alias))
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}
