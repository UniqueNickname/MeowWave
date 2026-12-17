//! Import only independently retrieved MusicBrainz metadata. Existing local
//! identities and user data are never merged by title.
use std::collections::HashSet;

use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{resolve_track, search_key};
use crate::{
    auth::{now_ms, AuthFailure},
    metadata::{Artist, ArtistCredit, Recording, Release},
};

#[derive(Clone, Copy)]
enum Kind {
    Artist,
    Recording,
    Group,
    Release,
}
impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Recording => "recording",
            Self::Group => "release_group",
            Self::Release => "release",
        }
    }
}

async fn existing(
    db: &mut SqliteConnection,
    kind: Kind,
    mbid: Uuid,
) -> Result<Option<String>, AuthFailure> {
    Ok(sqlx::query_scalar("SELECT coalesce(artist_id, recording_id, release_group_id, release_id)
         FROM catalog_external_ids WHERE provider='musicbrainz' AND entity_kind=? AND external_id=?")
        .bind(kind.name())
        .bind(mbid.to_string())
        .fetch_optional(db)
        .await?)
}

async fn identify(
    db: &mut SqliteConnection,
    kind: Kind,
    mbid: Uuid,
    id: &str,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO catalog_external_ids
        (provider, entity_kind, external_id, artist_id, recording_id, release_group_id, release_id)
        VALUES ('musicbrainz', ?, ?, ?, ?, ?, ?)",
    )
    .bind(kind.name())
    .bind(mbid.to_string())
    .bind(matches!(kind, Kind::Artist).then_some(id))
    .bind(matches!(kind, Kind::Recording).then_some(id))
    .bind(matches!(kind, Kind::Group).then_some(id))
    .bind(matches!(kind, Kind::Release).then_some(id))
    .execute(db)
    .await?;
    Ok(())
}

async fn evidence(
    db: &mut SqliteConnection,
    kind: Kind,
    id: &str,
    field: &str,
    value: Value,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query("INSERT INTO metadata_evidence (id, kind, entity_id, field, value, origin, confidence, observed_at)
        VALUES (?, ?, ?, ?, ?, 'musicbrainz', 1, ?)")
        .bind(Uuid::new_v4().to_string()).bind(kind.name()).bind(id).bind(field).bind(value.to_string()).bind(now)
        .execute(db).await?;
    Ok(())
}

fn label(value: &str) -> Result<(), AuthFailure> {
    if value.trim().is_empty() || value.chars().count() > 300 || value.chars().any(char::is_control)
    {
        return Err(AuthFailure::Validation);
    }
    Ok(())
}

fn validate_credits(credits: &[ArtistCredit]) -> Result<(), AuthFailure> {
    if credits.is_empty() || credits.len() > 20 {
        return Err(AuthFailure::Validation);
    }
    for credit in credits {
        label(&credit.name)?;
        label(&credit.artist.name)?;
        if credit.joinphrase.len() > 256 || credit.joinphrase.chars().any(char::is_control) {
            return Err(AuthFailure::Validation);
        }
    }
    Ok(())
}

fn date(value: Option<&str>) -> (Option<String>, &'static str) {
    let Some(value) = value else {
        return (None, "unknown");
    };
    let (full, precision) = match value.len() {
        4 => (format!("{value}-01-01"), "year"),
        7 => (format!("{value}-01"), "month"),
        10 => (value.to_owned(), "day"),
        _ => return (None, "unknown"),
    };
    let parts: Vec<_> = full.split('-').collect();
    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return (None, "unknown");
    }
    let parsed = parts[0]
        .parse::<i32>()
        .ok()
        .zip(parts[1].parse::<u8>().ok())
        .zip(parts[2].parse::<u8>().ok());
    if parsed.is_some_and(|((y, m), d)| {
        y > 0
            && time::Month::try_from(m)
                .ok()
                .is_some_and(|month| time::Date::from_calendar_date(y, month, d).is_ok())
    }) {
        (Some(full), precision)
    } else {
        (None, "unknown")
    }
}

async fn artist(
    db: &mut SqliteConnection,
    artist: &Artist,
    now: i64,
) -> Result<String, AuthFailure> {
    if let Some(id) = existing(db, Kind::Artist, artist.id).await? {
        return Ok(id);
    }
    label(&artist.name)?;
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id,name,sort_key,country,created_at) VALUES (?,?,?,?,?)")
        .bind(&id)
        .bind(&artist.name)
        .bind(search_key(&artist.name))
        .bind(&artist.country)
        .bind(now)
        .execute(&mut *db)
        .await?;
    identify(db, Kind::Artist, artist.id, &id).await?;
    evidence(db, Kind::Artist, &id, "name", json!(artist.name), now).await?;
    for alias in artist.aliases.iter().take(100) {
        if label(&alias.name).is_err() {
            continue;
        }
        sqlx::query("INSERT OR IGNORE INTO names (id,kind,entity_id,value,search_key,language,name_kind,origin)
            VALUES (?,'artist',?,?,?,?, 'alias','musicbrainz')")
            .bind(Uuid::new_v4().to_string()).bind(&id).bind(&alias.name).bind(search_key(&alias.name)).bind(&alias.locale)
            .execute(&mut *db).await?;
    }
    Ok(id)
}

pub(super) async fn recording(
    db: &mut SqliteConnection,
    value: &Recording,
    fallback: &[ArtistCredit],
    now: i64,
) -> Result<String, AuthFailure> {
    if let Some(id) = existing(db, Kind::Recording, value.id).await? {
        let canonical = resolve_track(db, &id)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?
            .id
            .to_string();
        observe_recording_links(db, &canonical, value).await?;
        return Ok(canonical);
    }
    label(&value.title)?;
    let credits = if value.artist_credit.is_empty() {
        fallback
    } else {
        &value.artist_credit
    };
    validate_credits(credits)?;
    let duration = value
        .length
        .filter(|length| *length > 0)
        .and_then(|length| i64::try_from(length).ok());
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision)
        VALUES (?,?,?,?,'unknown',?,1)",
    )
    .bind(&id)
    .bind(&value.title)
    .bind(search_key(&value.title))
    .bind(duration)
    .bind(now)
    .execute(&mut *db)
    .await?;
    identify(db, Kind::Recording, value.id, &id).await?;
    observe_recording_links(db, &id, value).await?;
    for (position, credit) in (1_i64..).zip(credits) {
        let artist_id = artist(db, &credit.artist, now).await?;
        sqlx::query("INSERT INTO recording_credits VALUES (?,?,?,'credited')")
            .bind(&id)
            .bind(position)
            .bind(artist_id)
            .execute(&mut *db)
            .await?;
    }
    evidence(db, Kind::Recording, &id, "metadata", json!({"title":value.title,"duration_ms":duration,"mbid":value.id,"isrcs":value.isrcs,"disambiguation":value.disambiguation,"credits":credits}), now).await?;
    publish_new_recording(db, &id, now).await?;
    Ok(id)
}

async fn observe_recording_links(
    db: &mut SqliteConnection,
    id: &str,
    value: &Recording,
) -> Result<(), AuthFailure> {
    super::external_ids::observe_spotify_urls(
        db,
        id,
        value
            .relations
            .iter()
            .filter_map(|relation| relation.url.as_ref().map(|url| url.resource.as_str())),
    )
    .await
}

pub(super) async fn publish_new_recording(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let track = resolve_track(db, id)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    sqlx::query(
        "INSERT INTO change_log (scope,kind,entity_key,version,payload,operation,created_at)
        VALUES ('catalog','recording',?,1,?,'upsert',?)",
    )
    .bind(id)
    .bind(serde_json::to_string(&track).map_err(|_| AuthFailure::Unavailable)?)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) async fn import(
    db: &mut SqliteConnection,
    value: &Release,
) -> Result<Uuid, AuthFailure> {
    if let Some(id) = existing(db, Kind::Release, value.id).await? {
        // On a repeated explicit import, retain new trusted links for tracks
        // already mapped to this release. Do not change its track list.
        for track in value
            .media
            .iter()
            .flat_map(|medium| &medium.tracks)
            .take(500)
        {
            if track.recording.relations.is_empty() {
                continue;
            }
            let Some(existing_id) = existing(db, Kind::Recording, track.recording.id).await? else {
                continue;
            };
            let belongs: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM release_tracks WHERE release_id=? AND recording_id=?)",
            )
            .bind(&id)
            .bind(&existing_id)
            .fetch_one(&mut *db)
            .await?;
            if !belongs {
                continue;
            }
            if let Some(canonical) = resolve_track(db, &existing_id).await? {
                observe_recording_links(db, &canonical.id.to_string(), &track.recording).await?;
            }
        }
        return Uuid::parse_str(&id).map_err(|_| AuthFailure::Unavailable);
    }
    label(&value.title)?;
    validate_credits(&value.artist_credit)?;
    let group = value
        .release_group
        .as_ref()
        .ok_or(AuthFailure::Validation)?;
    label(&group.title)?;
    let total = value
        .media
        .iter()
        .map(|medium| medium.tracks.len())
        .sum::<usize>();
    if value.media.is_empty() || value.media.len() > 32 || !(1..=500).contains(&total) {
        return Err(AuthFailure::Validation);
    }
    let mut discs = HashSet::new();
    for medium in &value.media {
        if medium.position == 0
            || !discs.insert(medium.position)
            || medium.tracks.is_empty()
            || medium
                .track_count
                .is_some_and(|count| count as usize != medium.tracks.len())
        {
            return Err(AuthFailure::Validation);
        }
        let mut positions = HashSet::new();
        for track in &medium.tracks {
            if track.position == 0 || !positions.insert(track.position) {
                return Err(AuthFailure::Validation);
            }
            label(&track.title)?;
            label(&track.number)?;
        }
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let group_id = if let Some(id) = existing(db, Kind::Group, group.id).await? {
        id
    } else {
        let id = Uuid::new_v4().to_string();
        let kind = match group.primary_type.as_deref() {
            Some("Album") => "album",
            Some("Single") => "single",
            Some("EP") => "ep",
            _ => "other",
        };
        let (first, precision) = date(group.first_release_date.as_deref());
        sqlx::query("INSERT INTO release_groups (id,title,sort_key,type,first_date,date_precision,created_at) VALUES (?,?,?,?,?,?,?)")
            .bind(&id).bind(&group.title).bind(search_key(&group.title)).bind(kind).bind(first).bind(precision).bind(now)
            .execute(&mut *db).await?;
        identify(db, Kind::Group, group.id, &id).await?;
        evidence(
            db,
            Kind::Group,
            &id,
            "metadata",
            json!({"mbid":group.id,"title":group.title,"date":group.first_release_date}),
            now,
        )
        .await?;
        id
    };
    let id = Uuid::new_v4();
    let key = id.to_string();
    let (release_date, precision) = date(value.date.as_deref());
    sqlx::query(
        "INSERT INTO releases (id,group_id,title,release_date,date_precision,territory,cover_ref,revision)
        VALUES (?,?,?,?,?,?,?,1)",
    )
    .bind(&key)
    .bind(group_id)
    .bind(&value.title)
    .bind(release_date)
    .bind(precision)
    .bind(&value.country)
    .bind(format!("/v1/catalog/releases/{key}/artwork"))
    .execute(&mut *db)
    .await?;
    identify(db, Kind::Release, value.id, &key).await?;
    evidence(db, Kind::Release, &key, "metadata", json!({"mbid":value.id,"title":value.title,"date":value.date,"credits":value.artist_credit}), now).await?;
    for (position, credit) in (1_i64..).zip(&value.artist_credit) {
        let artist_id = artist(db, &credit.artist, now).await?;
        sqlx::query("INSERT INTO release_credits VALUES (?,?,?,?,?)")
            .bind(&key)
            .bind(position)
            .bind(artist_id)
            .bind(&credit.name)
            .bind(&credit.joinphrase)
            .execute(&mut *db)
            .await?;
    }
    for medium in &value.media {
        for track in &medium.tracks {
            let recording_id = recording(db, &track.recording, &track.artist_credit, now).await?;
            sqlx::query("INSERT INTO release_tracks VALUES (?,?,?,?)")
                .bind(&key)
                .bind(i64::from(medium.position))
                .bind(i64::from(track.position))
                .bind(recording_id)
                .execute(&mut *db)
                .await?;
            sqlx::query("INSERT INTO release_track_metadata VALUES (?,?,?,?,?,?)")
                .bind(&key)
                .bind(i64::from(medium.position))
                .bind(i64::from(track.position))
                .bind(track.id.to_string())
                .bind(&track.title)
                .bind(&track.number)
                .execute(&mut *db)
                .await?;
        }
    }
    super::release_sync::publish(db, &key, now).await?;
    let recordings: Vec<String> =
        sqlx::query_scalar("SELECT DISTINCT recording_id FROM release_tracks WHERE release_id=?")
            .bind(&key)
            .fetch_all(&mut *db)
            .await?;
    for recording in recordings {
        super::projection::publish_update(db, &recording, now).await?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests;
