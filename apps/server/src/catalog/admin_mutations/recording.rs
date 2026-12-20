//! Recording edits preserve audio identity; placement plans affect only the exact recording.
use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{
    super::{projection, release_sync},
    album::Expected,
    model::{RecordingCredit, ReleaseTrack},
    state, write, Entity, Kind,
};
use crate::auth::AuthFailure;

const MAX_EDITIONS: usize = 50;
const MAX_POSITIONS: usize = 500;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordingDraft {
    title: String,
    version_kind: String,
    explicit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    aliases: Vec<String>,
    credits: Option<Vec<RecordingCredit>>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(deny_unknown_fields)]
pub(crate) struct Position {
    disc: u16,
    position: u16,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlacementDraft {
    release_id: Uuid,
    revision: String,
    positions: Vec<Position>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewDraft {
    recording: RecordingDraft,
    current_recording: Option<Expected>,
    #[serde(default)]
    placements: Vec<PlacementDraft>,
}

#[derive(sqlx::FromRow)]
struct Row {
    disc: u16,
    position: u16,
    recording_id: String,
    locked: bool,
}

struct Change {
    release_id: Uuid,
    title: String,
    before: BTreeSet<Position>,
    after: BTreeSet<Position>,
    tracks: Vec<ReleaseTrack>,
}

async fn entity(
    db: &mut SqliteConnection,
    input: RecordingDraft,
    current: Option<&Expected>,
) -> Result<Entity, AuthFailure> {
    let duration_ms = if let Some(target) = current {
        let state = state::current(db, Kind::Recording, target.id, &target.revision).await?;
        let saved = state["entity"]["duration_ms"].as_i64();
        if let Some(requested) = input.duration_ms {
            if saved.is_some_and(|ms| ms != requested) {
                return Err(AuthFailure::SyncConflict);
            }
            let has_asset: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM audio_assets WHERE recording_id=?)",
            )
            .bind(target.id.to_string())
            .fetch_one(&mut *db)
            .await?;
            if saved.is_none() && has_asset {
                return Err(AuthFailure::SyncConflict);
            }
        }
        saved.or(input.duration_ms)
    } else {
        input.duration_ms
    };
    let entity = Entity::Recording {
        title: input.title,
        duration_ms,
        version_kind: input.version_kind,
        explicit: input.explicit,
        aliases: Some(input.aliases),
        credits: input.credits,
    };
    entity.validate(current.is_none())?;
    if let Entity::Recording {
        credits: Some(rows),
        ..
    } = &entity
    {
        for row in rows {
            write::active_ref(db, Kind::Artist, row.artist_id).await?;
        }
    }
    Ok(entity)
}

async fn plan(
    db: &mut SqliteConnection,
    recording: Option<Uuid>,
    inputs: Vec<PlacementDraft>,
) -> Result<Vec<Change>, AuthFailure> {
    if inputs.len() > MAX_EDITIONS {
        return Err(AuthFailure::Validation);
    }
    let key = recording.map(|id| id.to_string());
    let mut seen = HashSet::new();
    let mut changes = Vec::new();
    for input in inputs {
        if !seen.insert(input.release_id) || input.positions.len() > MAX_POSITIONS {
            return Err(AuthFailure::Validation);
        }
        let after: BTreeSet<_> = input.positions.iter().copied().collect();
        if after.len() != input.positions.len()
            || after.iter().any(|row| row.disc == 0 || row.position == 0)
        {
            return Err(AuthFailure::Validation);
        }
        let current = state::current(db, Kind::Release, input.release_id, &input.revision).await?;
        let title = current["entity"]["title"]
            .as_str()
            .ok_or(AuthFailure::Unavailable)?
            .to_owned();
        let rows = sqlx::query_as::<_, Row>(
            "SELECT t.disc,t.position,t.recording_id,m.external_track_id IS NOT NULL AS locked
             FROM release_tracks t LEFT JOIN release_track_metadata m USING(release_id,disc,position)
             WHERE t.release_id=? ORDER BY t.disc,t.position LIMIT 501",
        ).bind(input.release_id.to_string()).fetch_all(&mut *db).await?;
        let mut before = BTreeSet::new();
        let mut tracks = Vec::new();
        for row in rows {
            let position = Position {
                disc: row.disc,
                position: row.position,
            };
            if key.as_deref() == Some(&row.recording_id) {
                if row.locked && !after.contains(&position) {
                    return Err(AuthFailure::SyncConflict);
                }
                before.insert(position);
            } else {
                if after.contains(&position) {
                    return Err(AuthFailure::SyncConflict);
                }
                tracks.push(ReleaseTrack {
                    disc: row.disc,
                    position: row.position,
                    recording_id: Uuid::parse_str(&row.recording_id)
                        .map_err(|_| AuthFailure::Unavailable)?,
                });
            }
        }
        if tracks.len() + before.len() > MAX_POSITIONS || tracks.len() + after.len() > MAX_POSITIONS
        {
            return Err(AuthFailure::SnapshotTooLarge);
        }
        if before != after {
            changes.push(Change {
                release_id: input.release_id,
                title,
                before,
                after,
                tracks,
            });
        }
    }
    Ok(changes)
}

pub(crate) async fn preview_recording(
    db: &mut SqliteConnection,
    draft: PreviewDraft,
) -> Result<Value, AuthFailure> {
    let recording = draft.current_recording.as_ref().map(|x| x.id);
    let _ = entity(db, draft.recording, draft.current_recording.as_ref()).await?;
    let changes = plan(db, recording, draft.placements).await?;
    Ok(json!({"changes":changes.into_iter().map(|c|
        json!({"release_id":c.release_id,"title":c.title,"before":c.before,"after":c.after})
    ).collect::<Vec<_>>() }))
}

pub(crate) async fn save_recording(
    db: &mut SqliteConnection,
    input: RecordingDraft,
    current: Option<Expected>,
    placements: Vec<PlacementDraft>,
    actor: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    let lock_duration = input.duration_ms.is_some();
    let entity = entity(db, input, current.as_ref()).await?;
    let changes = plan(db, current.as_ref().map(|x| x.id), placements).await?;
    let placements_changed = !changes.is_empty();
    let saved = write::apply_with_duration_lock(
        db,
        current.map(|x| (x.id, x.revision)),
        entity,
        actor,
        now,
        lock_duration,
    )
    .await?;
    let id = saved["id"]
        .as_str()
        .and_then(|x| Uuid::parse_str(x).ok())
        .ok_or(AuthFailure::Unavailable)?;
    for change in changes {
        let key = change.release_id.to_string();
        let mut tracks = change.tracks;
        tracks.extend(change.after.into_iter().map(|p| ReleaseTrack {
            disc: p.disc,
            position: p.position,
            recording_id: id,
        }));
        write::tracklist(db, &key, &tracks).await?;
        lock_tracklist(db, &key, actor, now).await?;
        sqlx::query("UPDATE releases SET revision=revision+1 WHERE id=?")
            .bind(&key)
            .execute(&mut *db)
            .await?;
        release_sync::publish(db, &key, now).await?;
    }
    if placements_changed {
        projection::publish_update(db, &id.to_string(), now).await?;
    }
    let view = state::read(db, Kind::Recording, id).await?;
    augment_recording_view(db, id, view).await
}

pub(crate) async fn augment_recording_view(
    db: &mut SqliteConnection,
    id: Uuid,
    mut view: Value,
) -> Result<Value, AuthFailure> {
    view["placements"] = list_placements(db, id).await?;
    let names: BTreeMap<String, String> = sqlx::query_as::<_, (String, String)>(
        "SELECT DISTINCT a.id,coalesce(p.display_name,a.name)
             FROM recording_credits c JOIN artists a ON a.id=c.artist_id
             LEFT JOIN admin_artist_profiles p ON p.artist_id=a.id
             WHERE c.recording_id=? ORDER BY a.id LIMIT 50",
    )
    .bind(id.to_string())
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    view["credit_names"] = json!(names);
    Ok(view)
}

async fn list_placements(db: &mut SqliteConnection, id: Uuid) -> Result<Value, AuthFailure> {
    let rows: Vec<(String, u16, u16, bool)> = sqlx::query_as(
        "SELECT t.release_id,t.disc,t.position,m.external_track_id IS NOT NULL
         FROM release_tracks t LEFT JOIN release_track_metadata m USING(release_id,disc,position)
         WHERE t.recording_id=? ORDER BY t.release_id,t.disc,t.position LIMIT 501",
    )
    .bind(id.to_string())
    .fetch_all(&mut *db)
    .await?;
    if rows.len() > MAX_POSITIONS {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    let mut by_release = BTreeMap::<String, Vec<Value>>::new();
    for (release, disc, pos, locked) in rows {
        by_release
            .entry(release)
            .or_default()
            .push(json!({"disc":disc,"position":pos,"locked":locked}));
    }
    if by_release.len() > MAX_EDITIONS {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    let mut placements = Vec::new();
    for (key, positions) in by_release {
        let uuid = Uuid::parse_str(&key).map_err(|_| AuthFailure::Unavailable)?;
        let release = state::read(db, Kind::Release, uuid).await?;
        placements.push(json!({
            "release_id":key,"title":release["entity"]["title"],"revision":release["revision"],
            "positions":positions,"archived":release["archived"]
        }));
    }
    Ok(json!(placements))
}

pub(super) async fn lock_tracklist(
    db: &mut SqliteConnection,
    release: &str,
    actor: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query("INSERT INTO metadata_evidence(id,kind,entity_id,field,value,origin,confidence,observed_at,locked_by)
        SELECT ?,'release',?,'tracklist',json_quote('manual'),'manual_override',1,?,?
        WHERE NOT EXISTS(SELECT 1 FROM metadata_evidence WHERE kind='release' AND entity_id=? AND field='tracklist' AND locked_by IS NOT NULL)")
        .bind(Uuid::new_v4().to_string()).bind(release).bind(now).bind(actor).bind(release).execute(db).await?;
    Ok(())
}
