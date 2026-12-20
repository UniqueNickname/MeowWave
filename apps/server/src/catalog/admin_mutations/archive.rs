use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::{state, Kind};

const WINDOW_MS: i64 = 5 * 60_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ArchiveTarget {
    kind: Kind,
    id: Uuid,
    expected_revision: String,
}

#[derive(sqlx::FromRow)]
struct Plan {
    kind: String,
    entity_id: String,
    revision: String,
    expires_at: i64,
    validated: bool,
}

impl Plan {
    fn target(&self) -> Result<(Kind, Uuid), AuthFailure> {
        let kind = match self.kind.as_str() {
            "artist" => Kind::Artist,
            "release_group" => Kind::ReleaseGroup,
            "release" => Kind::Release,
            "recording" => Kind::Recording,
            _ => return Err(AuthFailure::Unavailable),
        };
        let id = self
            .entity_id
            .parse()
            .map_err(|_| AuthFailure::Unavailable)?;
        Ok((kind, id))
    }
}

async fn find(
    db: &mut SqliteConnection,
    id: Uuid,
    actor: &str,
    device: &str,
    now: i64,
) -> Result<Plan, AuthFailure> {
    sqlx::query_as(
        "SELECT kind,entity_id,revision,expires_at,validated FROM admin_catalog_archive_plans
         WHERE id=? AND actor=? AND device=? AND expires_at>?",
    )
    .bind(id.to_string())
    .bind(actor)
    .bind(device)
    .bind(now)
    .fetch_optional(db)
    .await?
    .ok_or(AuthFailure::SyncConflict)
}

async fn ensure_archivable(
    db: &mut SqliteConnection,
    kind: Kind,
    entity: Uuid,
) -> Result<(), AuthFailure> {
    if kind == Kind::ReleaseGroup {
        let editions: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM releases r WHERE r.group_id=? AND NOT EXISTS(
               SELECT 1 FROM admin_catalog_entities e WHERE e.kind='release'
                 AND e.entity_id=r.id AND e.archived_at IS NOT NULL))",
        )
        .bind(entity.to_string())
        .fetch_one(&mut *db)
        .await?;
        if editions {
            return Err(AuthFailure::SyncConflict);
        }
    }
    Ok(())
}

pub(crate) async fn preview(
    db: &mut SqliteConnection,
    target: ArchiveTarget,
    actor: &str,
    device: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    let current = state::current(db, target.kind, target.id, &target.expected_revision).await?;
    ensure_archivable(db, target.kind, target.id).await?;
    sqlx::query("DELETE FROM admin_catalog_archive_plans WHERE expires_at<=?")
        .bind(now)
        .execute(&mut *db)
        .await?;
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM admin_catalog_archive_plans WHERE actor=? AND device=?",
    )
    .bind(actor)
    .bind(device)
    .fetch_one(&mut *db)
    .await?;
    if pending >= 64 {
        return Err(AuthFailure::RateLimited(300));
    }
    let plan = Uuid::new_v4();
    let expires = now.checked_add(WINDOW_MS).ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO admin_catalog_archive_plans(id,actor,device,kind,entity_id,revision,expires_at)
         VALUES(?,?,?,?,?,?,?)",
    ).bind(plan.to_string()).bind(actor).bind(device).bind(target.kind.key()).bind(target.id.to_string())
        .bind(target.expected_revision).bind(expires).execute(&mut *db).await?;
    Ok(
        json!({"plan_id":plan,"target":current,"expires_at_ms":expires,"validated":false,"preserves_references":true}),
    )
}

pub(crate) async fn validate(
    db: &mut SqliteConnection,
    id: Uuid,
    actor: &str,
    device: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    let plan = find(db, id, actor, device, now).await?;
    let (kind, entity) = plan.target()?;
    let current = state::current(db, kind, entity, &plan.revision).await?;
    ensure_archivable(db, kind, entity).await?;
    sqlx::query("UPDATE admin_catalog_archive_plans SET validated=1 WHERE id=?")
        .bind(id.to_string())
        .execute(&mut *db)
        .await?;
    Ok(
        json!({"plan_id":id,"target":current,"expires_at_ms":plan.expires_at,"validated":true,"preserves_references":true}),
    )
}

pub(crate) async fn apply_archive(
    db: &mut SqliteConnection,
    id: Uuid,
    actor: &str,
    device: &str,
    now: i64,
) -> Result<(Kind, Uuid, Value), AuthFailure> {
    let plan = find(db, id, actor, device, now).await?;
    if !plan.validated {
        return Err(AuthFailure::SyncConflict);
    }
    let (kind, entity) = plan.target()?;
    state::current(db, kind, entity, &plan.revision).await?;
    ensure_archivable(db, kind, entity).await?;
    state::stamp(db, kind, entity, actor, now, false).await?;
    sqlx::query("UPDATE admin_catalog_entities SET archived_at=? WHERE kind=? AND entity_id=?")
        .bind(now)
        .bind(kind.key())
        .bind(entity.to_string())
        .execute(&mut *db)
        .await?;
    sqlx::query("DELETE FROM admin_catalog_archive_plans WHERE id=?")
        .bind(id.to_string())
        .execute(&mut *db)
        .await?;
    Ok((kind, entity, state::read(db, kind, entity).await?))
}
