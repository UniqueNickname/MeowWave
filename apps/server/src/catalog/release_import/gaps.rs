//! Exact MusicBrainz identities may fill gaps, not overwrite existing fields.
use super::*;

pub(super) async fn identity_compatible(
    db: &mut SqliteConnection,
    canonical: &super::super::Track,
    proposed: &Recording,
    fallback: &[ArtistCredit],
) -> Result<bool, AuthFailure> {
    if !crate::metadata::resolver::compatible_refresh(
        &canonical.title,
        &canonical.version_kind,
        canonical.duration_ms,
        proposed,
    ) {
        return Ok(false);
    }
    let Some(primary) = proposed.artist_credit.first().or_else(|| fallback.first()) else {
        return Ok(true);
    };
    let known: Option<String> = sqlx::query_scalar(
        "SELECT x.external_id FROM recording_credits rc
         JOIN catalog_external_ids x ON x.artist_id=rc.artist_id
         WHERE rc.recording_id=? AND rc.position=(
             SELECT min(position) FROM recording_credits WHERE recording_id=rc.recording_id AND role='credited'
         ) AND rc.role='credited' AND x.provider='musicbrainz' AND x.entity_kind='artist' AND x.verified=1",
    ).bind(canonical.id.to_string()).fetch_optional(db).await?;
    Ok(known.is_none_or(|key| key == primary.artist.id.to_string()))
}

pub(in crate::catalog) async fn recording(
    db: &mut SqliteConnection,
    id: &str,
    value: &Recording,
    now: i64,
) -> Result<bool, AuthFailure> {
    // Do not apply a predecessor's fields through a redirect, and do not
    // override any reviewed facts. Matching names or ISRC alone is not proof.
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recordings r JOIN catalog_external_ids x ON x.recording_id=r.id
         WHERE r.id=? AND r.merged_to IS NULL AND x.provider='musicbrainz'
           AND x.entity_kind='recording' AND x.verified=1 AND x.external_id=?
           AND NOT EXISTS(SELECT 1 FROM metadata_evidence e
               WHERE e.kind='recording' AND e.entity_id=r.id AND e.locked_by IS NOT NULL AND e.origin<>'manual_override'))",
    ).bind(id).bind(value.id.to_string()).fetch_one(&mut *db).await?;
    if !eligible {
        return Ok(false);
    }
    let canonical = resolve_track(db, id)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    if !identity_compatible(db, &canonical, value, &[]).await? {
        return Ok(false);
    }
    let length = value
        .length
        .and_then(|length| i64::try_from(length).ok())
        .filter(|len| *len > 0);
    let mut changed = false;
    if let Some(length) = length {
        let update = sqlx::query(
            "UPDATE recordings SET duration_ms=? WHERE id=? AND duration_ms IS NULL
             AND NOT EXISTS(SELECT 1 FROM recording_metadata_locks
                 WHERE recording_id=recordings.id AND field='duration_ms')",
        )
        .bind(length)
        .bind(id)
        .execute(&mut *db)
        .await?;
        if update.rows_affected() != 0 {
            evidence(db, Kind::Recording, id, "duration_ms", json!(length), now).await?;
            changed = true;
        }
    }
    let missing: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM recording_credits WHERE recording_id=?)",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if missing && validate_credits(&value.artist_credit).is_ok() {
        for (position, credit) in (1_i64..).zip(&value.artist_credit) {
            let artist_id = artist(db, &credit.artist, now).await?;
            sqlx::query("INSERT INTO recording_credits VALUES (?,?,?,'credited')")
                .bind(id)
                .bind(position)
                .bind(artist_id)
                .execute(&mut *db)
                .await?;
        }
        evidence(
            db,
            Kind::Recording,
            id,
            "credits",
            json!(value.artist_credit),
            now,
        )
        .await?;
        changed = true;
    }
    // Do not reconcile two conflicting ISRC sets automatically.
    let has_isrc: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM metadata_evidence e JOIN catalog_isrc_evidence i ON i.evidence_id=e.id
         WHERE e.kind='recording' AND e.entity_id=?)",
    ).bind(id).fetch_one(&mut *db).await?;
    if !has_isrc {
        let codes: std::collections::BTreeSet<_> = value
            .isrcs
            .iter()
            .take(32)
            .map(|code| code.to_ascii_uppercase())
            .filter(|code| super::super::proposals::valid_isrc(code))
            .collect();
        if codes.len() == 1 {
            let code = codes.iter().next().ok_or(AuthFailure::Unavailable)?;
            evidence(db, Kind::Recording, id, "isrc", json!(code), now).await?;
            changed = true;
        }
    }
    if changed {
        super::super::projection::publish_update(db, id, now).await?;
    }
    Ok(changed)
}

pub(super) async fn group_date(
    db: &mut SqliteConnection,
    id: &str,
    value: Option<&str>,
    now: i64,
) -> Result<(), AuthFailure> {
    let (first, precision) = date(value);
    if let Some(first) = first {
        let changed = sqlx::query(
            "UPDATE release_groups SET first_date=?, date_precision=? WHERE id=? AND first_date IS NULL
             AND NOT EXISTS(SELECT 1 FROM metadata_evidence WHERE kind='release_group'
                 AND entity_id=release_groups.id AND locked_by IS NOT NULL)
             AND NOT EXISTS(SELECT 1 FROM admin_catalog_entities e WHERE e.kind='release_group' AND e.entity_id=release_groups.id)",
        ).bind(first).bind(precision).bind(id).execute(&mut *db).await?.rows_affected();
        if changed > 0 {
            evidence(
                db,
                Kind::ReleaseGroup,
                id,
                "first_date",
                json!({"value":value,"precision":precision}),
                now,
            )
            .await?;
            // Stored release projections include this group field.
            let releases: Vec<String> = sqlx::query_scalar(
                "SELECT id FROM releases WHERE group_id=? ORDER BY id LIMIT 501",
            )
            .bind(id)
            .fetch_all(&mut *db)
            .await?;
            if releases.len() > 500 {
                return Err(AuthFailure::SnapshotTooLarge);
            }
            for release in releases {
                publish_release(db, &release, now).await?;
            }
        }
    }
    Ok(())
}

pub(super) async fn release(
    db: &mut SqliteConnection,
    id: &str,
    value: &Release,
    now: i64,
) -> Result<(), AuthFailure> {
    let group = value
        .release_group
        .as_ref()
        .ok_or(AuthFailure::Validation)?;
    let group_id: Option<String> = sqlx::query_scalar(
        "SELECT r.group_id FROM releases r JOIN catalog_external_ids x ON x.release_group_id=r.group_id
         WHERE r.id=? AND x.provider='musicbrainz' AND x.entity_kind='release_group'
           AND x.external_id=? AND NOT EXISTS(SELECT 1 FROM metadata_evidence e
             WHERE e.kind='release' AND e.entity_id=r.id AND e.locked_by IS NOT NULL)
           AND NOT EXISTS(SELECT 1 FROM admin_catalog_entities e WHERE e.kind='release' AND e.entity_id=r.id)",
    ).bind(id).bind(group.id.to_string()).fetch_optional(&mut *db).await?;
    let Some(group_id) = group_id else {
        return Ok(());
    };
    group_date(db, &group_id, group.first_release_date.as_deref(), now).await?;
    let (release_date, precision) = date(value.date.as_deref());
    let changed_date = if let Some(date) = release_date {
        sqlx::query("UPDATE releases SET release_date=?,date_precision=? WHERE id=? AND release_date IS NULL")
            .bind(date).bind(precision).bind(id).execute(&mut *db).await?.rows_affected() != 0
    } else {
        false
    };
    if changed_date {
        evidence(
            db,
            Kind::Release,
            id,
            "release_date",
            json!({"value":value.date,"precision":precision}),
            now,
        )
        .await?;
    }
    let missing_credits: bool =
        sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM release_credits WHERE release_id=?)")
            .bind(id)
            .fetch_one(&mut *db)
            .await?;
    if missing_credits {
        write_release_credits(db, id, &value.artist_credit, now).await?;
        evidence(
            db,
            Kind::Release,
            id,
            "credits",
            json!(value.artist_credit),
            now,
        )
        .await?;
    }
    // Never splice a guessed layout into any pre-existing track list.
    let missing_tracks: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM release_tracks WHERE release_id=?1)
               AND NOT EXISTS(SELECT 1 FROM metadata_evidence WHERE kind='release' AND entity_id=?1
                   AND field='tracklist' AND locked_by IS NOT NULL)",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if missing_tracks {
        write_tracks(db, id, value, now).await?;
        evidence(db, Kind::Release, id, "tracklist", json!({"mbid":value.id,"track_count":value.media.iter().map(|disc|disc.tracks.len()).sum::<usize>()}), now).await?;
    }
    if changed_date || missing_credits || missing_tracks {
        publish_release(db, id, now).await?;
    }
    if missing_tracks {
        publish_placements(db, id, now).await?;
    }
    Ok(())
}

async fn publish_release(db: &mut SqliteConnection, id: &str, now: i64) -> Result<(), AuthFailure> {
    sqlx::query("UPDATE releases SET revision=revision+1 WHERE id=?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    super::super::release_sync::publish(db, id, now).await
}
