//! Backfill artwork from exact NetEase identities without changing audio or library rows.
use meowwave_native_music::discovery_id::Entity;
use reqwest::Url;
use sqlx::SqlitePool;
use uuid::Uuid;

use super::{discovery, AuthFailure, Catalog, Image};
use crate::metadata::source::NETEASE_ARTWORK;

pub(super) async fn fetch(
    catalog: &Catalog,
    kind: Entity,
    id: u64,
    url: Option<Url>,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if !NETEASE_ARTWORK.permitted(&catalog.database).await {
        return Ok(None);
    }
    let url = if let Some(url) = url {
        Some(url)
    } else if let Some(provider) = catalog.netease.as_ref() {
        provider.exact_cover(kind, id).await
    } else {
        None
    };
    let Some(url) = url else { return Ok(None) };
    discovery::fetch_bound_cover(catalog, url, account).await
}

async fn recording_identity(database: &SqlitePool, id: Uuid) -> Result<Option<u64>, AuthFailure> {
    let (metadata, verified): (Option<String>, Option<String>) = sqlx::query_as(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
            JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT
            (SELECT json_extract(e.value,'$.discovery_id') FROM metadata_evidence e
              WHERE e.entity_id IN (SELECT id FROM chain) AND e.kind='recording'
              AND e.field='metadata' AND e.origin='netease'
              ORDER BY e.observed_at DESC, e.id DESC LIMIT 1),
            (SELECT CASE WHEN count(*)=1 THEN min(s.external_key) END FROM recording_sources s
              WHERE s.recording_id IN (SELECT id FROM chain) AND s.provider='netease'
              AND (EXISTS(SELECT 1 FROM playback_source_observations p WHERE p.source_id=s.id)
                   OR EXISTS(SELECT 1 FROM storage_source_observations d WHERE d.source_id=s.id)))",
    )
    .bind(id.to_string())
    .fetch_one(database)
    .await?;
    Ok(metadata
        .as_deref()
        .and_then(|id| Entity::Track.netease_number(id))
        .or_else(|| verified?.parse::<u64>().ok().filter(|id| *id > 0)))
}

pub(super) async fn recording_cover(
    catalog: &Catalog,
    recording: Uuid,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if !NETEASE_ARTWORK.permitted(&catalog.database).await {
        return Ok(None);
    }
    let Some(id) = recording_identity(&catalog.database, recording).await? else {
        return Ok(None);
    };
    fetch(catalog, Entity::Track, id, None, account).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn old_recording_cover_only_uses_exact_or_confirmed_netease_identity() {
        let temp = tempfile::tempdir().unwrap();
        let db = crate::open_database(&temp.path().join("covers.sqlite"))
            .await
            .unwrap();
        let recording = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO recordings
            (id,title,sort_key,duration_ms,version_kind,added_at,revision)
            VALUES (?, 'Track', 'track', 180000, 'unknown', 1, 1)",
        )
        .bind(recording.to_string())
        .execute(&db)
        .await
        .unwrap();
        for (source, provider, external) in [
            ("a", "netease", "42"),
            ("b", "netease", "43"),
            ("c", "soundcloud", "42"),
        ] {
            sqlx::query("INSERT INTO recording_sources(id,recording_id,provider,external_key) VALUES (?,?,?,?)")
                .bind(source).bind(recording.to_string()).bind(provider).bind(external).execute(&db).await.unwrap();
        }
        assert_eq!(recording_identity(&db, recording).await.unwrap(), None);
        sqlx::query("INSERT INTO playback_source_observations VALUES ('a', 1), ('c', 1)")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(recording_identity(&db, recording).await.unwrap(), Some(42));
        sqlx::query("INSERT INTO storage_source_observations (source_id,duration_ms,observed_at) VALUES ('b', 180000, 1)")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(recording_identity(&db, recording).await.unwrap(), None);
        sqlx::query("INSERT INTO metadata_evidence (id,kind,entity_id,field,value,origin,confidence,observed_at)
            VALUES ('exact','recording',?,'metadata','{\"discovery_id\":\"ne-t-44\"}','netease',1,1)")
            .bind(recording.to_string()).execute(&db).await.unwrap();
        assert_eq!(recording_identity(&db, recording).await.unwrap(), Some(44));
    }
}
