//! Owner-only aggregate of ready audio assets. An asset on multiple nodes counts once.
use std::{collections::BTreeMap, net::SocketAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Serialize;
use sqlx::SqliteConnection;

use crate::{
    auth::{local_peer, AuthFailure},
    operations::respond,
};

use super::{admin::require_owner, StorageState};

pub(super) mod report;

#[derive(Serialize, sqlx::FromRow)]
struct InventoryRow {
    origin: String,
    files: i64,
    bytes: i64,
}

async fn inventory(db: &mut SqliteConnection) -> Result<Vec<InventoryRow>, sqlx::Error> {
    sqlx::query_as(
        "WITH ready AS (
             SELECT a.size_bytes,
                 COALESCE(json_extract(a.provenance,'$.origin.provider'),s.provider) AS provider,
                 json_extract(a.provenance,'$.downloaded_via') AS delivery,
                 json_extract(a.provenance,'$.local_file') AS local_file, a.legacy_source_provider
             FROM audio_assets a LEFT JOIN recording_sources s ON s.id = a.originating_source_id
             WHERE a.verification_state='verified' AND EXISTS (
                 SELECT 1 FROM storage_audio_objects l
                 JOIN storage_nodes n ON n.id=l.node_id AND n.enabled=1 AND n.revoked_at IS NULL
                 JOIN storage_objects o ON o.node_id=l.node_id AND o.object_key=l.object_key
                      AND o.status='ready' AND o.generation=n.generation
                 WHERE l.asset_id=a.id
             )
         )
         SELECT CASE WHEN provider IN ('youtube','soundcloud','hitmos_fm','bandcamp','netease','khinsider','vk_music','flacora','monochrome') THEN provider
                     WHEN delivery='manual' THEN 'manual'
                     WHEN delivery='local_import' OR local_file=1 THEN 'import'
                     WHEN legacy_source_provider IS NOT NULL THEN legacy_source_provider
                     ELSE 'unknown' END AS origin,
                count(*) AS files, sum(size_bytes) AS bytes
         FROM ready GROUP BY origin ORDER BY files DESC, origin",
    )
    .fetch_all(db)
    .await
}

#[derive(Default, Serialize)]
struct Summary {
    outcomes: BTreeMap<String, i64>,
    attempts: i64,
    successes: i64,
    failures: i64,
    samples: i64,
    mean_ms: Option<i64>,
    last_error: Option<String>,
    last_error_at_ms: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct Detail {
    provider: String,
    outcome: String,
    elapsed_ms: i64,
    observed_at_ms: i64,
}

async fn operations(
    db: &mut SqliteConnection,
    now: i64,
) -> Result<BTreeMap<String, BTreeMap<&'static str, Summary>>, sqlx::Error> {
    let events = sqlx::query_as::<_, Detail>(
        "SELECT provider, outcome, elapsed_ms, observed_at_ms FROM storage_source_samples
         WHERE observed_at_ms>? ORDER BY observed_at_ms,rowid LIMIT ?",
    )
    .bind(report::cutoff(now))
    .bind(report::LIMIT)
    .fetch_all(db)
    .await?;
    let mut result = BTreeMap::<String, BTreeMap<_, Summary>>::new();
    for event in events {
        let row = result
            .entry(event.provider)
            .or_default()
            .entry("download")
            .or_default();
        *row.outcomes.entry(event.outcome.clone()).or_default() += 1;
        if matches!(
            event.outcome.as_str(),
            "disabled" | "unsupported" | "canceled"
        ) {
            continue;
        }
        row.attempts += 1;
        if event.outcome == "success" {
            row.successes += 1;
            row.samples += 1;
            *row.mean_ms.get_or_insert(0) += event.elapsed_ms;
        } else {
            row.failures += 1;
            row.last_error = Some(event.outcome);
            row.last_error_at_ms = Some(event.observed_at_ms);
        }
    }
    for row in result.values_mut().flat_map(BTreeMap::values_mut) {
        row.mean_ms = row
            .mean_ms
            .filter(|_| row.samples >= 3)
            .map(|total| total / row.samples);
    }
    Ok(result)
}

pub(super) async fn read(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_owner(&mut tx, &headers).await?;
    let files = inventory(&mut tx).await?;
    let operations = operations(
        &mut tx,
        crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(
            serde_json::json!({"files": files, "operations": operations, "event_limit": report::LIMIT, "window_hours": 24}),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn counts_a_verified_asset_once_and_ignores_stale_missing_or_revoked_copies() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            "CREATE TABLE audio_assets (id TEXT, size_bytes INTEGER, provenance TEXT,
                                        originating_source_id TEXT, verification_state TEXT, legacy_source_provider TEXT);
             CREATE TABLE recording_sources (id TEXT, provider TEXT);
             CREATE TABLE storage_audio_objects (asset_id TEXT,node_id TEXT,object_key TEXT);
             CREATE TABLE storage_nodes (id TEXT,enabled INT,revoked_at INT,generation INT);
             CREATE TABLE storage_objects (node_id TEXT,object_key TEXT,status TEXT,generation INT);
             INSERT INTO storage_nodes VALUES ('a',1,NULL,2),('b',1,NULL,2),('c',1,42,2);
             INSERT INTO recording_sources VALUES ('source','youtube');
             INSERT INTO audio_assets VALUES ('1',300,NULL,'source','verified',NULL),
                ('2',20,NULL,NULL,'verified',NULL),('3',50,NULL,NULL,'verified',NULL),
                ('4',70,NULL,NULL,'rejected',NULL),('5',90,NULL,NULL,'verified',NULL),
                ('6',45,'{\"downloaded_via\":\"client_fallback\",\"local_file\":true}',NULL,'verified',NULL);
             INSERT INTO storage_audio_objects VALUES ('1','a','one'),('1','b','one'),
                ('2','a','two'),('3','a','three'),('4','a','four'),('5','c','five'),('6','a','six');
             INSERT INTO storage_objects VALUES ('a','one','ready',2),('b','one','ready',2),
                ('a','two','ready',1),('a','three','missing',2),('a','four','ready',2),('c','five','ready',2),('a','six','ready',2);",
        ).execute(&mut db).await.unwrap();
        let rows = inventory(&mut db).await.unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows
            .iter()
            .any(|row| row.origin == "youtube" && row.files == 1 && row.bytes == 300));
        assert!(rows
            .iter()
            .any(|row| row.origin == "import" && row.files == 1 && row.bytes == 45));
    }
}

#[cfg(test)]
mod legacy_tests {
    use super::*;
    use sqlx::Connection;

    #[tokio::test]
    async fn migration_keeps_byte_provenance_and_uses_only_unambiguous_observed_sources() {
        let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql(
            r#"CREATE TABLE storage_client_upload_leases(job_id TEXT);
               CREATE TABLE audio_assets(id TEXT,recording_id TEXT,verification_state TEXT,
                 duration_ms INTEGER,originating_source_id TEXT,provenance TEXT);
               CREATE TABLE recording_sources(id TEXT,recording_id TEXT,provider TEXT);
               CREATE TABLE storage_source_observations(source_id TEXT,duration_ms INTEGER);
               INSERT INTO audio_assets VALUES
                 ('estimated','a','verified',90000,NULL,NULL), ('conflicting','b','verified',90000,NULL,NULL),
                 ('without-attempt','c','verified',90000,NULL,NULL), ('import','a','verified',90000,NULL,'{"downloaded_via":"local_import"}'),
                 ('verified','a','verified',90000,'actual','{"origin":{"provider":"youtube"}}'),
                 ('bad-duration','a','verified',120000,NULL,NULL), ('pending','a','pending',90000,NULL,NULL);
               INSERT INTO recording_sources VALUES ('sound','a','soundcloud'),('y','b','youtube'),
                 ('s','b','soundcloud'),('untried','c','youtube');
               INSERT INTO storage_source_observations VALUES ('sound',89900),('y',90000),('s',90000);"#,
        ).execute(&mut db).await.unwrap();
        sqlx::raw_sql(include_str!(
            "../../migrations/0105_legacy_storage_audio_source.sql"
        ))
        .execute(&mut db)
        .await
        .unwrap();
        let estimated: Vec<(String,String)> = sqlx::query_as(
            "SELECT id,legacy_source_provider FROM audio_assets WHERE legacy_source_provider IS NOT NULL",
        ).fetch_all(&mut db).await.unwrap();
        assert_eq!(estimated, vec![("estimated".into(), "soundcloud".into())]);
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM audio_assets WHERE provenance IS NOT NULL"
            )
            .fetch_one(&mut db)
            .await
            .unwrap(),
            2
        );
    }
}
