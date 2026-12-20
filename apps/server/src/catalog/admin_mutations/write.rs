use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::AuthFailure;

use super::{
    super::{projection, release_sync, search_key},
    model::{calendar, RecordingCredit, ReleaseCredit, ReleaseTrack, ReleaseType},
    state, Entity, Kind,
};

pub(crate) async fn apply(
    db: &mut SqliteConnection,
    id: Option<(Uuid, String)>,
    entity: Entity,
    actor: &str,
    now: i64,
) -> Result<Value, AuthFailure> {
    apply_with_duration_lock(db, id, entity, actor, now, true).await
}

pub(super) async fn apply_with_duration_lock(
    db: &mut SqliteConnection,
    id: Option<(Uuid, String)>,
    entity: Entity,
    actor: &str,
    now: i64,
    lock_duration: bool,
) -> Result<Value, AuthFailure> {
    let create = id.is_none();
    let kind = entity.kind();
    entity.validate(create)?;
    let id = match id {
        Some((id, revision)) => {
            state::current(db, kind, id, &revision).await?;
            id
        }
        None => Uuid::new_v4(),
    };
    let key = id.to_string();
    match &entity {
        Entity::Artist {
            name,
            country,
            aliases,
            display_name,
            biography,
            language,
        } => {
            sqlx::query(
                "INSERT INTO artists(id,name,sort_key,country,created_at) VALUES(?,?,?,?,?)
                 ON CONFLICT(id) DO UPDATE SET name=excluded.name,sort_key=excluded.sort_key,country=excluded.country",
            ).bind(&key).bind(name).bind(search_key(name)).bind(country).bind(now).execute(&mut *db).await?;
            sqlx::query("DELETE FROM names WHERE kind='artist' AND entity_id=? AND origin='manual_override'")
                .bind(&key).execute(&mut *db).await?;
            sqlx::query("DELETE FROM names WHERE kind='artist' AND entity_id=? AND name_kind='display' AND origin='manual_profile'")
                .bind(&key).execute(&mut *db).await?;
            if let Some(display) = display_name {
                sqlx::query(
                    "INSERT INTO names(id,kind,entity_id,value,search_key,name_kind,origin)
                     VALUES(?,'artist',?,?,?,'display','manual_profile')",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&key)
                .bind(display)
                .bind(search_key(display))
                .execute(&mut *db)
                .await?;
            }
            sqlx::query(
                "INSERT INTO admin_artist_profiles(artist_id,display_name,biography,language)
                 VALUES(?,?,?,?) ON CONFLICT(artist_id) DO UPDATE SET display_name=excluded.display_name,
                    biography=excluded.biography,language=excluded.language",
            ).bind(&key).bind(display_name).bind(biography).bind(language).execute(&mut *db).await?;
            for alias in aliases {
                sqlx::query(
                    "INSERT INTO names(id,kind,entity_id,value,search_key,name_kind,origin)
                     VALUES(?,'artist',?,?,?,'alias','manual_override')
                     ON CONFLICT(kind,entity_id,search_key,name_kind) DO NOTHING",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(&key)
                .bind(alias)
                .bind(search_key(alias))
                .execute(&mut *db)
                .await?;
            }
            publish_artist_dependents(db, &key, now).await?;
        }
        Entity::ReleaseGroup {
            title,
            release_type,
            first_date,
            aliases,
        } => {
            let (date, precision) = calendar(first_date.as_deref())?;
            sqlx::query(
                "INSERT INTO release_groups(id,title,sort_key,type,first_date,date_precision,created_at,is_compilation) VALUES(?,?,?,?,?,?,?,?)
                 ON CONFLICT(id) DO UPDATE SET title=excluded.title,sort_key=excluded.sort_key,type=excluded.type,
                     first_date=excluded.first_date,date_precision=excluded.date_precision,is_compilation=excluded.is_compilation",
            ).bind(&key).bind(title).bind(search_key(title)).bind(release_type.key())
                .bind(date).bind(precision).bind(now).bind(matches!(release_type, ReleaseType::Compilation)).execute(&mut *db).await?;
            if let Some(aliases) = aliases {
                super::album::write_aliases(db, kind, &key, aliases).await?;
            }
            let releases: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM releases WHERE group_id=? ORDER BY id LIMIT 501",
            )
            .bind(&key)
            .fetch_all(&mut *db)
            .await?;
            publish_releases(db, &releases, now).await?;
        }
        Entity::Release {
            group_id,
            title,
            release_date,
            territory,
            credits,
            tracks,
            details,
        } => {
            let group = group_id.to_string();
            let prior: Option<String> =
                sqlx::query_scalar("SELECT group_id FROM releases WHERE id=?")
                    .bind(&key)
                    .fetch_optional(&mut *db)
                    .await?;
            if prior.as_ref().is_some_and(|old| old != &group) {
                // An established edition is never reparented as a metadata edit.
                return Err(AuthFailure::SyncConflict);
            }
            active_ref(db, Kind::ReleaseGroup, *group_id).await?;
            let (date, precision) = calendar(release_date.as_deref())?;
            sqlx::query(
                "INSERT INTO releases(id,group_id,title,release_date,date_precision,territory,revision)
                 VALUES(?,?,?,?,?,?,1) ON CONFLICT(id) DO UPDATE SET title=excluded.title,
                 release_date=excluded.release_date,date_precision=excluded.date_precision,
                 territory=excluded.territory,revision=revision+1",
            ).bind(&key).bind(group).bind(title).bind(date).bind(precision).bind(territory).execute(&mut *db).await?;
            if let Some(details) = details {
                super::album::write_aliases(db, kind, &key, &details.aliases).await?;
                sqlx::query("UPDATE releases SET label=? WHERE id=?")
                    .bind(&details.label)
                    .bind(&key)
                    .execute(&mut *db)
                    .await?;
            }
            if let Some(credits) = credits {
                release_credits(db, &key, credits).await?;
            }
            let mut recordings = edition_recordings(db, &key).await?;
            if let Some(tracks) = tracks {
                tracklist(db, &key, tracks).await?;
                super::recording::lock_tracklist(db, &key, actor, now).await?;
                recordings.extend(tracks.iter().map(|row| row.recording_id.to_string()));
            }
            release_sync::publish(db, &key, now).await?;
            for recording in recordings {
                projection::publish_update(db, &recording, now).await?;
            }
        }
        Entity::Recording {
            title,
            duration_ms,
            version_kind,
            explicit,
            credits,
            aliases,
        } => {
            sqlx::query(
                "INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,explicit,added_at,revision)
                 VALUES(?,?,?,?,?,?,?,1) ON CONFLICT(id) DO UPDATE SET title=excluded.title,
                 sort_key=excluded.sort_key,duration_ms=excluded.duration_ms,version_kind=excluded.version_kind,
                 explicit=excluded.explicit",
            ).bind(&key).bind(title).bind(search_key(title)).bind(duration_ms).bind(version_kind)
                .bind(explicit).bind(now).execute(&mut *db).await?;
            if let Some(credits) = credits {
                recording_credits(db, &key, credits).await?;
            }
            if let Some(aliases) = aliases {
                super::album::write_aliases(db, kind, &key, aliases).await?;
            }
            projection::publish_update(db, &key, now).await?;
            sqlx::query(
                "INSERT INTO recording_metadata_locks(recording_id,field,revision)
                 SELECT r.id,f.value,r.revision FROM recordings r
                 JOIN json_each('[\"title\",\"duration_ms\",\"version_kind\",\"explicit\"]') f
                 WHERE r.id=? AND (f.value<>'duration_ms' OR ?)
                 ON CONFLICT(recording_id,field) DO UPDATE SET revision=excluded.revision",
            )
            .bind(&key)
            .bind(lock_duration)
            .execute(&mut *db)
            .await?;
        }
    }
    state::stamp(db, kind, id, actor, now, create).await?;
    state::record_evidence(db, id, &entity, actor, now).await?;
    state::read(db, kind, id).await
}

pub(super) async fn active_ref(
    db: &mut SqliteConnection,
    kind: Kind,
    id: Uuid,
) -> Result<(), AuthFailure> {
    let existence_sql = match kind {
        Kind::Artist => "SELECT EXISTS(SELECT 1 FROM artists WHERE id=?1)",
        Kind::ReleaseGroup => "SELECT EXISTS(SELECT 1 FROM release_groups WHERE id=?1)",
        Kind::Recording => {
            "SELECT EXISTS(SELECT 1 FROM recordings WHERE id=?1 AND merged_to IS NULL)"
        }
        Kind::Release => unreachable!("editions are never child references in this API"),
    };
    let key = id.to_string();
    let exists: bool = sqlx::query_scalar(existence_sql)
        .bind(&key)
        .fetch_one(&mut *db)
        .await?;
    let archived: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_catalog_entities WHERE kind=? AND entity_id=? AND archived_at IS NOT NULL)",
    ).bind(kind.key()).bind(&key).fetch_one(db).await?;
    if !exists || archived {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

async fn recording_credits(
    db: &mut SqliteConnection,
    id: &str,
    rows: &[RecordingCredit],
) -> Result<(), AuthFailure> {
    for row in rows {
        active_ref(db, Kind::Artist, row.artist_id).await?;
    }
    sqlx::query("DELETE FROM recording_credits WHERE recording_id=?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    for (position, row) in rows.iter().enumerate() {
        sqlx::query(
            "INSERT INTO recording_credits(recording_id,position,artist_id,role) VALUES(?,?,?,?)",
        )
        .bind(id)
        .bind(position as i64 + 1)
        .bind(row.artist_id.to_string())
        .bind(&row.role)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

async fn release_credits(
    db: &mut SqliteConnection,
    id: &str,
    rows: &[ReleaseCredit],
) -> Result<(), AuthFailure> {
    for row in rows {
        active_ref(db, Kind::Artist, row.artist_id).await?;
    }
    sqlx::query("DELETE FROM release_credits WHERE release_id=?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    for (position, row) in rows.iter().enumerate() {
        sqlx::query("INSERT INTO release_credits(release_id,position,artist_id,credited_name,joinphrase) VALUES(?,?,?,?,?)")
            .bind(id).bind(position as i64+1).bind(row.artist_id.to_string())
            .bind(&row.credited_name).bind(&row.joinphrase).execute(&mut *db).await?;
    }
    Ok(())
}

pub(super) async fn tracklist(
    db: &mut SqliteConnection,
    id: &str,
    rows: &[ReleaseTrack],
) -> Result<(), AuthFailure> {
    let previous: Vec<(i64, i64, String, bool)> = sqlx::query_as(
        "SELECT t.disc,t.position,t.recording_id,m.external_track_id IS NOT NULL
         FROM release_tracks t LEFT JOIN release_track_metadata m USING (release_id,disc,position)
         WHERE t.release_id=? ORDER BY t.disc,t.position LIMIT 501",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    if previous.len() > 500 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    let desired: BTreeMap<_, _> = rows
        .iter()
        .map(|r| {
            (
                (i64::from(r.disc), i64::from(r.position)),
                r.recording_id.to_string(),
            )
        })
        .collect();
    let mut unchanged = BTreeSet::new();
    for (disc, position, id_at_position, external) in previous {
        if desired.get(&(disc, position)) == Some(&id_at_position) {
            unchanged.insert((disc, position));
        } else if external {
            // Imported placement metadata belongs to this exact position and recording.
            return Err(AuthFailure::SyncConflict);
        } else {
            sqlx::query("DELETE FROM release_tracks WHERE release_id=? AND disc=? AND position=?")
                .bind(id)
                .bind(disc)
                .bind(position)
                .execute(&mut *db)
                .await?;
        }
    }
    for row in rows {
        let key = (i64::from(row.disc), i64::from(row.position));
        if unchanged.contains(&key) {
            continue;
        }
        active_ref(db, Kind::Recording, row.recording_id).await?;
        sqlx::query(
            "INSERT INTO release_tracks(release_id,disc,position,recording_id) VALUES(?,?,?,?)",
        )
        .bind(id)
        .bind(key.0)
        .bind(key.1)
        .bind(row.recording_id.to_string())
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}

async fn edition_recordings(
    db: &mut SqliteConnection,
    id: &str,
) -> Result<BTreeSet<String>, AuthFailure> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT r.id FROM release_tracks t JOIN recordings r ON r.id=t.recording_id
         WHERE t.release_id=? AND r.merged_to IS NULL ORDER BY r.id LIMIT 501",
    )
    .bind(id)
    .fetch_all(db)
    .await?;
    if rows.len() > 500 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    Ok(rows.into_iter().collect())
}

async fn publish_releases(
    db: &mut SqliteConnection,
    releases: &[String],
    now: i64,
) -> Result<(), AuthFailure> {
    if releases.len() > 500 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    for id in releases {
        sqlx::query("UPDATE releases SET revision=revision+1 WHERE id=?")
            .bind(id)
            .execute(&mut *db)
            .await?;
        release_sync::publish(db, id, now).await?;
    }
    Ok(())
}

async fn publish_artist_dependents(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let recordings: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT r.id FROM recording_credits c JOIN recordings r ON r.id=c.recording_id
         WHERE c.artist_id=? AND r.merged_to IS NULL ORDER BY r.id LIMIT 501",
    )
    .bind(id)
    .fetch_all(&mut *db)
    .await?;
    if recordings.len() > 500 {
        return Err(AuthFailure::SnapshotTooLarge);
    }
    let releases:Vec<String>=sqlx::query_scalar(
        "SELECT release_id FROM release_credits WHERE artist_id=?1
         UNION SELECT rt.release_id FROM release_tracks rt JOIN recording_credits c ON c.recording_id=rt.recording_id
         WHERE c.artist_id=?1 ORDER BY 1 LIMIT 501",
    ).bind(id).fetch_all(&mut *db).await?;
    publish_releases(db, &releases, now).await?;
    for recording in recordings {
        projection::publish_update(db, &recording, now).await?;
    }
    Ok(())
}
