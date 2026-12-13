//! Resolve descriptors for published recommendation snapshots without downloading audio.
use std::time::Duration;

use meowwave_native_music::{source_resolution::find_source, ExternalTrack};
use sqlx::SqlitePool;
use tokio::time;
use uuid::Uuid;

const RETRY_MS: i64 = 15 * 60 * 1000;

#[derive(Debug, sqlx::FromRow)]
struct Target {
    id: String,
    title: String,
    duration_ms: i64,
    artist: String,
}

enum Poll {
    Idle,
    Found,
    Missing,
}

fn probe_delay(failures: &mut u32, found: bool) -> Duration {
    if found {
        *failures = 0;
        return Duration::from_secs(5);
    }
    let seconds = (30_u64 << (*failures).min(4)).min(300);
    *failures = (*failures + 1).min(4);
    Duration::from_secs(seconds)
}

pub(super) async fn run(database: &SqlitePool) {
    let mut failures = 0;
    loop {
        match poll_one(database).await {
            Ok(Poll::Found) => time::sleep(probe_delay(&mut failures, true)).await,
            Ok(Poll::Missing) => time::sleep(probe_delay(&mut failures, false)).await,
            Ok(Poll::Idle) => time::sleep(Duration::from_secs(2)).await,
            Err(error) => {
                eprintln!("Recommendation source preparation failed: {error}");
                time::sleep(Duration::from_secs(15)).await;
            }
        }
    }
}

async fn next_target(database: &SqlitePool, now: i64) -> Result<Option<Target>, sqlx::Error> {
    sqlx::query_as(
        "WITH RECURSIVE latest AS (
             SELECT run.id, run.kind FROM recommendation_runs run JOIN users u ON u.id=run.user_id
             WHERE u.status='active' AND run.state IN ('ready','partial')
               AND run.slot=(SELECT max(other.slot) FROM recommendation_runs other
                   WHERE other.user_id=run.user_id AND other.kind=run.kind
                     AND other.state IN ('ready','partial'))
         ), chosen(id) AS (
             SELECT i.recording_id FROM recommendation_run_items i JOIN latest l ON l.id=i.run_id
             UNION
             SELECT rt.recording_id FROM recommendation_run_items i JOIN latest l ON l.id=i.run_id
             JOIN release_tracks rt ON rt.release_id=i.release_id WHERE l.kind='weekly_releases'
         ), canonical(id, merged_to) AS (
             SELECT r.id,r.merged_to FROM recordings r JOIN chosen c ON c.id=r.id
             UNION
             SELECT r.id,r.merged_to FROM recordings r JOIN canonical c ON r.id=c.merged_to
         ), related(root,id) AS (
             SELECT id,id FROM canonical WHERE merged_to IS NULL
             UNION
             SELECT rel.root,r.id FROM recordings r JOIN related rel ON r.merged_to=rel.id
         ), targets AS (
             SELECT r.id,r.title,r.duration_ms,
                 (SELECT a.name FROM catalog_display_credits c JOIN artists a ON a.id=c.artist_id
                  WHERE c.recording_id=r.id ORDER BY c.position LIMIT 1) AS artist
             FROM recordings r JOIN canonical c ON c.id=r.id
             WHERE c.merged_to IS NULL AND r.duration_ms BETWEEN 1 AND 1200000
               AND r.version_kind IN ('unknown','master','original')
               AND NOT EXISTS (SELECT 1 FROM recording_sources s JOIN related rel ON rel.id=s.recording_id
                   WHERE rel.root=r.id)
               AND NOT EXISTS (
                   SELECT 1 FROM audio_assets a JOIN related rel ON rel.id=a.recording_id
                   JOIN storage_audio_objects x ON x.asset_id=a.id
                   JOIN storage_objects o ON o.node_id=x.node_id AND o.object_key=x.object_key
                   JOIN storage_nodes n ON n.id=o.node_id
                   WHERE rel.root=r.id AND a.verification_state='verified' AND o.status='ready'
                     AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id=a.id AND p.kind='audio')
                     AND o.object_key=a.sha256 AND o.size_bytes=a.size_bytes AND o.size_bytes>0
                     AND ((a.container='m4a' AND a.codec='aac') OR (a.container='flac' AND a.codec='flac')
                       OR (a.container='mp3' AND a.codec='mp3') OR (a.container='wav' AND a.codec='pcm_s16le'))
                     AND n.enabled=1 AND n.revoked_at IS NULL AND n.last_heartbeat>?2
                     AND o.generation=n.generation
               )
               AND NOT EXISTS (SELECT 1 FROM recommendation_source_attempts a
                   WHERE a.recording_id=r.id AND a.retry_after>?1)
         )
         SELECT id,title,duration_ms,artist FROM targets WHERE artist IS NOT NULL AND artist!=''
         ORDER BY coalesce((SELECT retry_after FROM recommendation_source_attempts a WHERE a.recording_id=targets.id),0),id LIMIT 1",
    )
    .bind(now)
    .bind(now - 60_000)
    .fetch_optional(database)
    .await
}

async fn defer(database: &SqlitePool, id: &str, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO recommendation_source_attempts(recording_id,retry_after) VALUES (?,?)
         ON CONFLICT(recording_id) DO UPDATE SET retry_after=excluded.retry_after",
    )
    .bind(id)
    .bind(now + RETRY_MS)
    .execute(database)
    .await?;
    Ok(())
}

async fn store_source(
    database: &SqlitePool,
    target: &Target,
    source: &ExternalTrack,
) -> Result<(), sqlx::Error> {
    // Never merge different recordings or label a successful probe as playback.
    sqlx::query(
        "INSERT INTO recording_sources(id,recording_id,provider,external_key)
         SELECT ?,r.id,?,? FROM recordings r WHERE r.id=? AND r.merged_to IS NULL
           AND r.title=? AND r.duration_ms=? AND r.version_kind IN ('unknown','master','original')
           AND (SELECT a.name FROM catalog_display_credits c JOIN artists a ON a.id=c.artist_id
                WHERE c.recording_id=r.id ORDER BY c.position LIMIT 1)=?
           AND NOT EXISTS (SELECT 1 FROM recording_sources s WHERE s.recording_id=r.id)
         ON CONFLICT(provider,external_key) DO NOTHING",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(source.provider.as_str())
    .bind(&source.external_id)
    .bind(&target.id)
    .bind(&target.title)
    .bind(target.duration_ms)
    .bind(&target.artist)
    .execute(database)
    .await?;
    Ok(())
}

async fn poll_one(database: &SqlitePool) -> Result<Poll, sqlx::Error> {
    let now = super::clock()?;
    let Some(target) = next_target(database, now).await? else {
        return Ok(Poll::Idle);
    };
    defer(database, &target.id, now).await?;
    // Network probes and external processes run outside the SQLite write lock.
    let artist = target.artist.clone();
    let title = target.title.clone();
    let duration_ms = target.duration_ms as u64;
    let source =
        tokio::task::spawn_blocking(move || find_source(&artist, &title, duration_ms, || true))
            .await
            .map_err(|error| sqlx::Error::Protocol(error.to_string()))?;
    if let Some(source) = source {
        store_source(database, &target, &source).await?;
        Ok(Poll::Found)
    } else {
        Ok(Poll::Missing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meowwave_native_music::MusicProvider;

    #[test]
    fn background_probe_backoff_is_bounded_and_resets_after_success() {
        let mut failures = 0;
        assert_eq!(probe_delay(&mut failures, false), Duration::from_secs(30));
        assert_eq!(probe_delay(&mut failures, false), Duration::from_secs(60));
        for _ in 0..10 {
            probe_delay(&mut failures, false);
        }
        assert_eq!(probe_delay(&mut failures, false), Duration::from_secs(300));
        assert_eq!(probe_delay(&mut failures, true), Duration::from_secs(5));
        assert_eq!(probe_delay(&mut failures, false), Duration::from_secs(30));
    }

    #[tokio::test]
    async fn collects_weekly_album_tracks_and_other_current_snapshots_without_downloads() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open_database(&directory.path().join("sources.sqlite"))
            .await
            .unwrap();
        crate::scheduler::tests::fixtures::add_radio_seed_fixture(&db, "2026-01-01").await;
        sqlx::raw_sql(
            "INSERT INTO recommendation_runs(id,user_id,kind,slot,config_version,state,published_at)
                 VALUES ('weekly','carol','weekly_releases','2026-01-01','v1','ready',1),
                        ('daily','carol','daily_mix','2026-01-01','v1','ready',1),
                        ('old','carol','daily_mix','2025-12-31','v1','ready',0),
                        ('theme','carol','thematic','2026-01-01','v1','partial',1);
             INSERT INTO release_tracks(release_id,disc,position,recording_id)
                 VALUES ('rel-1',1,2,'rec-2');
             INSERT INTO recommendation_run_items(run_id,position,recording_id,release_id)
                 VALUES ('weekly',0,'rec-1','rel-1'),('daily',0,'rec-3',NULL),
                        ('old',0,'rec-4',NULL),('theme',0,'rec-3',NULL);",
        )
        .execute(&db)
        .await
        .unwrap();
        let first = next_target(&db, 1000).await.unwrap().unwrap();
        assert_eq!(first.id, "rec-1");
        let source = ExternalTrack {
            provider: MusicProvider::HitmosFm,
            external_id: "123".into(),
            title: first.title.clone(),
            channel: None,
            artists: vec![first.artist.clone()],
            duration_ms: Some(first.duration_ms as u64),
        };
        store_source(&db, &first, &source).await.unwrap();
        let second = next_target(&db, 1000).await.unwrap().unwrap();
        assert_eq!(second.id, "rec-2");
        defer(&db, &second.id, 1000).await.unwrap();
        let third = next_target(&db, 1000).await.unwrap().unwrap();
        assert_eq!(third.id, "rec-3");
        defer(&db, &third.id, 1000).await.unwrap();
        assert!(next_target(&db, 1000).await.unwrap().is_none());
        assert_eq!(
            next_target(&db, 1000 + RETRY_MS).await.unwrap().unwrap().id,
            "rec-2"
        );
        let observations: i64 =
            sqlx::query_scalar("SELECT count(*) FROM playback_source_observations")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(observations, 0);
        let assets: i64 = sqlx::query_scalar("SELECT count(*) FROM audio_assets")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(assets, 0);
    }
}
