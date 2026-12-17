use std::collections::BTreeSet;

use sqlx::SqliteConnection;

use crate::{
    auth::AuthFailure,
    catalog::{
        external_ids::{canonical_spotify, lookup_spotify, normalized_isrc, spotify_uri, Lookup},
        resolve_track,
    },
};

use super::{ImportItem, ItemState, MatchOutcome};

pub(super) fn normalize(item: &mut ImportItem) {
    if let Some(reference) = item.provider_ref.as_deref().and_then(canonical_spotify) {
        item.provider_ref = Some(reference);
    }
    if let Some(isrc) = item.isrc.as_deref().and_then(normalized_isrc) {
        item.isrc = Some(isrc);
    }
}

pub(super) async fn match_spotify(
    db: &mut SqliteConnection,
    user: &str,
    item: &ImportItem,
) -> Result<Option<MatchOutcome>, AuthFailure> {
    let Some(reference) = item.provider_ref.as_deref() else {
        return Ok(None);
    };
    let Some(id) = spotify_uri(reference) else {
        return Ok(None);
    };
    // Preserve legacy owner-only links across URI spelling and import formats.
    let historical: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT recording_id FROM import_links
         WHERE user_id=? AND lower(substr(provider_ref,1,14))='spotify:track:'
           AND substr(provider_ref,15)=substr(?,15)",
    )
    .bind(user)
    .bind(reference)
    .fetch_all(&mut *db)
    .await?;
    let mut candidates = BTreeSet::new();
    for recording in historical {
        if let Some(track) = resolve_track(db, &recording).await? {
            candidates.insert(track.id.to_string());
        }
    }
    let already_imported = !candidates.is_empty();
    let conflict = match lookup_spotify(db, id).await? {
        Lookup::Known(track) => {
            candidates.insert(track.to_string());
            false
        }
        Lookup::Unknown => false,
        Lookup::Conflict(recording) => {
            candidates.extend(recording.map(|id| id.to_string()));
            true
        }
    };
    if candidates.is_empty() && !conflict {
        return Ok(None);
    }
    if let Some(choice) = item.recording_id {
        if let Some(track) = resolve_track(db, &choice.to_string()).await? {
            candidates.insert(track.id.to_string());
        }
    }
    if !conflict && candidates.len() == 1 {
        return Ok(Some(MatchOutcome {
            state: ItemState::Exact,
            recording_id: candidates.pop_first(),
            already_imported,
            ..MatchOutcome::default()
        }));
    }
    let state = if candidates.is_empty() {
        ItemState::Unmatched
    } else {
        ItemState::Probable
    };
    Ok(Some(MatchOutcome {
        state,
        candidates: candidates.into_iter().collect(),
        ..MatchOutcome::default()
    }))
}

pub(super) async fn has_isrc(
    db: &mut SqliteConnection,
    canonical_id: &str,
    isrc: &str,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE aliases(id) AS (
           SELECT ?1 UNION SELECT r.id FROM recordings r JOIN aliases a ON r.merged_to=a.id
         )
         SELECT EXISTS(
           SELECT 1 FROM aliases a JOIN metadata_evidence e ON e.entity_id=a.id
           JOIN json_each(e.value,'$.isrcs') identifier
           WHERE e.kind='recording' AND e.field='metadata' AND e.origin='musicbrainz'
             AND identifier.type='text' AND upper(replace(identifier.value,'-',''))=?2
         )",
    )
    .bind(canonical_id)
    .bind(isrc)
    .fetch_one(db)
    .await?)
}
