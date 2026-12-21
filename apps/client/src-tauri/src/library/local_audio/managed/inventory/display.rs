use std::collections::HashMap;

use serde_json::{json, Value};
use sqlx::SqliteConnection;

use super::{AudioError, DownloadDisplay, ManagedAudio, Uuid, ERROR};
use crate::library::catalog::{display_metadata::DisplayMetadata, projection};

const CHUNK: usize = 200;

pub(super) async fn assemble(
    db: &mut SqliteConnection,
    device: Uuid,
    assets: Vec<ManagedAudio>,
    preview: bool,
) -> Result<Vec<(ManagedAudio, DownloadDisplay)>, AudioError> {
    if assets.is_empty() {
        return Ok(Vec::new());
    }
    // Expand each cached release once, not once per managed recording.
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "WITH ranked AS (
          SELECT a.recording_id,r.entity_id,json_extract(r.payload,'$.release.title') AS title,
            row_number() OVER (PARTITION BY a.recording_id ORDER BY
              CASE json_extract(r.payload,'$.release.type')
                 WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
              r.entity_id) AS rank
          FROM cached_entities r JOIN json_each(r.payload,'$.tracks') track
          JOIN managed_audio a ON a.recording_id=CASE WHEN track.type='object' THEN json_extract(track.value,'$.recording_id') END
          WHERE r.kind='release' AND (?1 IS NULL OR a.recording_id IN (SELECT value FROM json_each(?1)))
        ) SELECT recording_id,entity_id,title FROM ranked WHERE rank=1",
    )
    .bind(preview.then(|| json!(assets.iter().map(|asset| &asset.recording_id).collect::<Vec<_>>()).to_string()))
    .fetch_all(&mut *db)
    .await
    .map_err(|_| ERROR)?;
    let mut placements: HashMap<_, _> = rows
        .into_iter()
        .filter_map(|(recording, id, title)| Some((recording, (id, title?))))
        .collect();
    let mut assets = assets.into_iter();
    let mut result = Vec::with_capacity(assets.len());
    loop {
        let chunk: Vec<_> = assets.by_ref().take(CHUNK).collect();
        if chunk.is_empty() {
            break;
        }
        let ids: Vec<_> = chunk
            .iter()
            .filter_map(|a| Uuid::parse_str(&a.recording_id).ok())
            .collect();
        let mut projections = projection::read_display_batch(db, device, &ids)
            .await
            .map_err(|_| ERROR)?;
        let mut hints = projection::read_hints(db, device, &ids)
            .await
            .map_err(|_| ERROR)?;
        let (mut identities, mut recoveries) = observations(db, device, &ids).await?;
        for asset in chunk {
            let id = &asset.recording_id;
            let display = describe(
                projections.remove(id).unwrap_or_default(),
                hints.remove(id),
                placements.remove(id),
                identities.remove(id).unwrap_or_default(),
                recoveries.remove(id),
            );
            result.push((asset, display));
        }
    }
    Ok(result)
}

type ObservationBatch = (HashMap<String, Vec<String>>, HashMap<String, String>);

async fn observations(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[Uuid],
) -> Result<ObservationBatch, AudioError> {
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "WITH RECURSIVE linked(requested,id) AS (
           SELECT value,value FROM json_each(?1)
           UNION SELECT l.requested,r.entity_id FROM cached_entities r JOIN linked l
              ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         ), observations AS (
           SELECT l.requested,p.provider,p.external_key,p.display_metadata
           FROM linked l JOIN provider_observations p ON p.recording_id=l.id WHERE p.device_id=?2
         ), known_discovery AS (
           SELECT requested,json_extract(display_metadata,'$.discovery_id') AS discovery_id FROM observations
           UNION SELECT l.requested,json_extract(a.catalog_payload,'$.metadata.discovery_id')
           FROM linked l JOIN managed_audio a ON a.recording_id=l.id
         ), hinted AS (
           SELECT o.requested,h.candidate_key,h.observed_at,
             row_number() OVER (PARTITION BY o.requested ORDER BY h.observed_at DESC,h.candidate_key) AS rank
           FROM observations o JOIN discovery_source_hints h
             ON json_extract(h.payload,'$.provider')=o.provider AND json_extract(h.payload,'$.external_id')=o.external_key
           WHERE json_valid(h.candidate_key)
         )
         SELECT requested,'key','external:'||provider||':'||external_key FROM observations
         UNION SELECT requested,'key','discovery:'||json_extract(display_metadata,'$.discovery_id')
           FROM observations WHERE json_extract(display_metadata,'$.discovery_id') IS NOT NULL
         UNION SELECT d.requested,'key','discovery:'||a.alias_id FROM known_discovery d
           JOIN verified_discovery_recording_aliases a ON a.discovery_id=d.discovery_id
         UNION SELECT requested,'key','discovery:'||json_extract(candidate_key,'$[0]')
           FROM hinted WHERE json_extract(candidate_key,'$[0]') IS NOT NULL
         UNION SELECT requested,'recovery',substr(json_extract(candidate_key,'$[1]')||' '||
             json_extract(candidate_key,'$[2]'),1,200)
           FROM hinted WHERE rank=1 AND json_extract(candidate_key,'$[1]') IS NOT NULL
                                     AND json_extract(candidate_key,'$[2]') IS NOT NULL",
    )
    .bind(json!(ids).to_string())
    .bind(device.to_string())
    .fetch_all(db)
    .await
    .map_err(|_| ERROR)?;
    let mut keys = HashMap::<String, Vec<String>>::new();
    let mut queries = HashMap::new();
    for (id, kind, value) in rows {
        if kind == "key" {
            keys.entry(id).or_default().push(value);
        } else {
            queries.insert(id, value);
        }
    }
    Ok((keys, queries))
}

fn describe(
    current: Value,
    hint: Option<DisplayMetadata>,
    placement: Option<(String, String)>,
    identity_keys: Vec<String>,
    recovery: Option<String>,
) -> DownloadDisplay {
    let value = |key: &str| current["metadata"][key].as_str().map(str::to_owned);
    let title = current["title"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| hint.as_ref().map(|value| value.title.clone()));
    let names = current["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| artist["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let artist = (!names.is_empty())
        .then_some(names)
        .or_else(|| value("artist_label"))
        .or_else(|| hint.as_ref().map(|value| value.artist.clone()));
    let album = value("album_title")
        .or_else(|| placement.as_ref().map(|(_, title)| title.clone()))
        .or_else(|| hint.as_ref().and_then(|value| value.album.clone()));
    let discovery_track_id = value("discovery_id")
        .or_else(|| hint.as_ref().and_then(|value| value.discovery_id.clone()));
    let discovery_artist_id = current["artists"][0]["discovery_id"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| value("discovery_artist_id"))
        .or_else(|| hint.as_ref().and_then(|value| value.artist_id.clone()));
    let discovery_album_id = value("discovery_album_id");
    let artist_artwork_url = current["artists"][0]["artwork"]
        .as_str()
        .map(str::to_owned)
        .or_else(|| {
            hint.as_ref()
                .and_then(|value| value.artist_artwork_url.clone())
        });
    let artwork_key = value("artwork_url")
        .or_else(|| value("release_id"))
        .or_else(|| placement.map(|(id, _)| id))
        .or_else(|| hint.and_then(|value| value.artwork_url));
    let recovery_query = if artist.is_none()
        || album.is_none()
        || artwork_key.is_none()
        || discovery_artist_id.is_none()
        || discovery_album_id.is_none()
    {
        recovery
    } else {
        None
    };
    DownloadDisplay {
        identity_keys,
        discovery_track_id,
        discovery_artist_id,
        discovery_album_id,
        title,
        artist,
        version_kind: current["version_kind"].as_str().map(str::to_owned),
        album,
        artwork_key,
        artist_artwork_url,
        recovery_query,
    }
}
