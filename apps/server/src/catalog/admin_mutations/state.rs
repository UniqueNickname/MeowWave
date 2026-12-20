use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::{auth::AuthFailure, operations::digest_of};

use super::{Entity, Kind};

const ARTIST: &str = "SELECT json_object('kind','artist','name',a.name,'country',a.country,
    'display_name',p.display_name,'biography',p.biography,'language',p.language,
    'aliases',json((SELECT json_group_array(value) FROM (
        SELECT value FROM names WHERE kind='artist' AND entity_id=a.id AND origin='manual_override' ORDER BY search_key
    )))), a.created_at FROM artists a LEFT JOIN admin_artist_profiles p ON p.artist_id=a.id WHERE a.id=?";
const GROUP: &str =
    "SELECT json_object('kind','release_group','title',g.title,'release_type',CASE WHEN g.is_compilation=1 THEN 'compilation' ELSE g.type END,
    'aliases',json((SELECT json_group_array(value) FROM (SELECT value FROM names WHERE kind='release_group'
        AND entity_id=g.id AND origin='manual_override' ORDER BY search_key))),
    'first_date',CASE g.date_precision WHEN 'year' THEN substr(g.first_date,1,4)
       WHEN 'month' THEN substr(g.first_date,1,7) WHEN 'day' THEN g.first_date END),
    created_at FROM release_groups g WHERE id=?";
const RELEASE: &str = "SELECT json_object('kind','release','group_id',r.group_id,'title',r.title,'territory',r.territory,
    'details',json_object('label',r.label,'aliases',json((SELECT json_group_array(value) FROM (SELECT value FROM names
        WHERE kind='release' AND entity_id=r.id AND origin='manual_override' ORDER BY search_key)))),
    'release_date',CASE r.date_precision WHEN 'year' THEN substr(r.release_date,1,4)
        WHEN 'month' THEN substr(r.release_date,1,7) WHEN 'day' THEN r.release_date END,
    'credits',json((SELECT json_group_array(json_object('artist_id',artist_id,'credited_name',credited_name,
        'joinphrase',joinphrase)) FROM (SELECT * FROM release_credits WHERE release_id=r.id ORDER BY position))),
    'tracks',json((SELECT json_group_array(json_object('recording_id',recording_id,'disc',disc,'position',position))
        FROM (SELECT * FROM release_tracks WHERE release_id=r.id ORDER BY disc,position)))),
    revision FROM releases r WHERE id=?";
const RECORDING: &str = "SELECT json_object('kind','recording','title',r.title,'duration_ms',r.duration_ms,
    'aliases',json((SELECT json_group_array(value) FROM (SELECT value FROM names
       WHERE kind='recording' AND entity_id=r.id AND origin='manual_override' AND name_kind='alias' ORDER BY search_key))),
    'version_kind',r.version_kind,'explicit',json(CASE r.explicit WHEN 1 THEN 'true' WHEN 0 THEN 'false' ELSE 'null' END),
    'credits',json((SELECT json_group_array(json_object('artist_id',artist_id,'role',role))
        FROM (SELECT * FROM recording_credits WHERE recording_id=r.id ORDER BY position)))),
    revision FROM recordings r WHERE id=? AND merged_to IS NULL";

pub(crate) async fn read(
    db: &mut SqliteConnection,
    kind: Kind,
    id: Uuid,
) -> Result<Value, AuthFailure> {
    let id = id.to_string();
    let sql = match kind {
        Kind::Artist => ARTIST,
        Kind::ReleaseGroup => GROUP,
        Kind::Release => RELEASE,
        Kind::Recording => RECORDING,
    };
    let (entity, canonical_revision): (String, i64) = sqlx::query_as(sql)
        .bind(&id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(|| kind.missing())?;
    let external_ids = if kind == Kind::Artist {
        super::artist::external_ids(&mut *db, &id).await?
    } else {
        Vec::new()
    };
    let recording_titles: std::collections::BTreeMap<String, String> = if kind == Kind::Release {
        sqlx::query_as::<_, (String, String)>(
            "SELECT DISTINCT r.id,r.title FROM release_tracks t JOIN recordings r ON r.id=t.recording_id
             WHERE t.release_id=? ORDER BY r.id LIMIT 500",
        ).bind(&id).fetch_all(&mut *db).await?.into_iter().collect()
    } else {
        Default::default()
    };
    let state: Option<(i64, bool, Option<i64>)> = sqlx::query_as(
        "SELECT revision,created_manually,archived_at FROM admin_catalog_entities WHERE kind=? AND entity_id=?",
    )
    .bind(kind.key()).bind(&id).fetch_optional(db).await?;
    let (counter, created_manually, archived_at) = state.unwrap_or((0, false, None));
    let entity: Value = serde_json::from_str(&entity).map_err(|_| AuthFailure::Unavailable)?;
    let fingerprint = digest_of(
        "catalog_revision",
        &id,
        &json!([canonical_revision, counter, archived_at, entity]),
    )?;
    let mut result = json!({
        "id": id,
        "revision": URL_SAFE_NO_PAD.encode(fingerprint),
        "entity": entity,
        "external_ids": external_ids,
        "manually_created": created_manually,
        "manually_edited": counter > 0,
        "archived": archived_at.is_some(),
    });
    if kind == Kind::Release {
        result["recording_titles"] = json!(recording_titles);
    }
    Ok(result)
}

pub(super) async fn current(
    db: &mut SqliteConnection,
    kind: Kind,
    id: Uuid,
    revision: &str,
) -> Result<Value, AuthFailure> {
    if revision.len() != 43 {
        return Err(AuthFailure::Validation);
    }
    let state = read(db, kind, id).await?;
    if state["archived"] == true || state["revision"] != revision {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(state)
}

pub(super) async fn stamp(
    db: &mut SqliteConnection,
    kind: Kind,
    id: Uuid,
    actor: &str,
    now: i64,
    create: bool,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO admin_catalog_entities(kind,entity_id,revision,created_manually,updated_by,updated_at)
         VALUES(?,?,1,?,?,?)
         ON CONFLICT(kind,entity_id) DO UPDATE SET revision=revision+1,updated_by=excluded.updated_by,
             updated_at=excluded.updated_at",
    ).bind(kind.key()).bind(id.to_string()).bind(create).bind(actor).bind(now).execute(db).await?;
    Ok(())
}

pub(super) async fn record_evidence(
    db: &mut SqliteConnection,
    id: Uuid,
    entity: &Entity,
    actor: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let value = serde_json::to_string(entity).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at,locked_by)
         VALUES(?,?,?,'admin_entity',?,'manual_override',1,?,?)",
    ).bind(Uuid::new_v4().to_string()).bind(entity.kind().key()).bind(id.to_string()).bind(value)
        .bind(now).bind(actor).execute(db).await?;
    Ok(())
}
