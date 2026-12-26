use super::{AuthClient, Profile, Uuid};
use crate::library::profile_db;

pub(super) async fn read(
    state: &AuthClient,
    profile: &Profile,
    recording: Uuid,
) -> Option<(Option<String>, Option<String>)> {
    let path = profile_db::profile_path(&state.data_root, &profile.origin, profile.account).ok()?;
    if !path.exists() {
        return None;
    }
    let mut db = profile_db::open_database(&path).await.ok()?;
    if let Ok(Some(metadata)) = super::super::catalog::display_metadata::read(
        &mut db,
        profile.device,
        &recording.to_string(),
    )
    .await
    {
        if metadata.discovery_id.is_some() {
            return Some((metadata.discovery_id, Some(metadata.artist)));
        }
        let cached = cached_hint(&mut db, profile.device, recording).await;
        return cached.or(Some((None, Some(metadata.artist))));
    }
    cached_hint(&mut db, profile.device, recording).await
}

async fn cached_hint(
    db: &mut sqlx::SqliteConnection,
    device: Uuid,
    recording: Uuid,
) -> Option<(Option<String>, Option<String>)> {
    sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
           SELECT ?2 UNION SELECT r.entity_id FROM cached_entities r JOIN linked l
           ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         )
         SELECT min(json_extract(h.candidate_key,'$[0]')),
                min(json_extract(h.candidate_key,'$[1]'))
         FROM provider_observations o JOIN discovery_source_hints h
         ON json_extract(h.payload,'$.provider')=o.provider
         AND json_extract(h.payload,'$.external_id')=o.external_key
         WHERE o.device_id=?1 AND o.recording_id IN (SELECT id FROM linked)
           AND json_valid(h.candidate_key)
         HAVING count(DISTINCT json_extract(h.candidate_key,'$[0]'))=1
           AND count(DISTINCT json_extract(h.candidate_key,'$[1]'))=1",
    )
    .bind(device.to_string())
    .bind(recording.to_string())
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
}
