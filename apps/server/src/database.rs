use std::{path::Path, time::Duration};

use sqlx::{
    migrate::Migrator,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
    SqlitePool,
};

static MIGRATIONS: Migrator = sqlx::migrate!();

pub fn sqlite_options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(5))
}

pub async fn open_database(path: &Path) -> Result<SqlitePool, sqlx::Error> {
    let database = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlite_options(path))
        .await?;
    if let Err(error) = MIGRATIONS.run(&database).await {
        if !matches!(error, sqlx::migrate::MigrateError::VersionMismatch(175)) {
            return Err(error.into());
        }
        // The first phone release embedded 0175 with CRLF instead of LF.
        sqlx::query(
            "UPDATE _sqlx_migrations SET checksum = X'CEF08F2CB02763A5FF099FD8F8C0AC5CABE848F763FB939576513180D54DAFFD2FF9C571DECEB4971F8B2A0BA163F2FB'
             WHERE version = 175 AND success = 1
             AND checksum = X'0899A8D222C6C7A9945D9E987AD7952EC11E8BA6456CDA724BF865E4632597592F2472D80323555B2088283878A6DC7E'",
        )
        .execute(&database)
        .await?;
        MIGRATIONS.run(&database).await?;
    }
    crate::sync::backfill_playback_attempts(&database).await?;
    crate::sync::backfill_listening_daily(&database).await?;
    Ok(database)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    #[tokio::test]
    async fn generation_migration_preserves_existing_runs_streams_and_receipts() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("previous.sqlite");
        let database = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(sqlite_options(&path))
            .await
            .unwrap();
        let previous = Migrator {
            migrations: Cow::Owned(
                MIGRATIONS
                    .iter()
                    .filter(|m| m.version < 106)
                    .cloned()
                    .collect(),
            ),
            ..Migrator::DEFAULT
        };
        previous.run(&database).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO users VALUES ('owner','Owner','owner','hash','user','active',1,0,0);
             INSERT INTO devices(id,user_id,name,platform,last_seen) VALUES ('dev','owner','Device','windows',0);
             INSERT INTO recommendation_runs
                (id,user_id,kind,slot,state,config_version,published_at,release_catalog_revision)
             VALUES ('mix','owner','daily_mix','2026-12-15','ready','previous',1,4);
             INSERT INTO recommendation_run_items (run_id,position,recording_id,scoring_source)
             VALUES ('mix',0,'music','{\"kind\":\"metadata\"}');
             INSERT INTO radio_stations
                (id,user_id,seed_kind,seed_id,config_version,created_at,updated_at)
             VALUES ('station','owner','artist','artist','previous',1,1);
             INSERT INTO recommendation_streams
                (id,user_id,device_id,station_id,kind,config_version,revision,issued,last_activity_at,expires_at)
             VALUES ('stream','owner','dev','station','radio','previous',1,'[\"music\"]',1,99);
             INSERT INTO recommendation_stream_batches (stream_id,revision,response,created_at)
             VALUES ('stream',1,'{\"original\":true}',1);
             INSERT INTO recommendation_stream_receipts
                (user_id,device_id,request_id,digest,stream_id,revision)
             VALUES ('owner','dev','request',zeroblob(32),'stream',1);",
        ).execute(&database).await.unwrap();
        database.close().await;
        let upgraded = open_database(&path).await.unwrap();

        let run: (String, i64, i64, String) = sqlx::query_as(
            "SELECT r.id,r.generation_revision,r.release_catalog_revision,i.recording_id
             FROM recommendation_current_runs r JOIN recommendation_run_items i ON i.run_id=r.id",
        )
        .fetch_one(&upgraded)
        .await
        .unwrap();
        assert_eq!(run, ("mix".into(), 1, 4, "music".into()));
        let replay: (String, Option<String>) = sqlx::query_as(
            "SELECT b.response,b.generation_evidence FROM recommendation_stream_batches b
             JOIN recommendation_stream_receipts r ON r.stream_id=b.stream_id AND r.revision=b.revision
             WHERE r.request_id='request'",
        ).fetch_one(&upgraded).await.unwrap();
        assert_eq!(replay, ("{\"original\":true}".into(), None));
        assert!(sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&upgraded)
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn storage_priority_migration_maps_legacy_values_onto_the_unified_scale() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy-priority.sqlite");
        let database = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(sqlite_options(&path))
            .await
            .unwrap();
        let previous = Migrator {
            migrations: Cow::Owned(
                MIGRATIONS
                    .iter()
                    .filter(|m| m.version < 159)
                    .cloned()
                    .collect(),
            ),
            ..Migrator::DEFAULT
        };
        previous.run(&database).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES ('upgrade','Upgrade','upgrade','original',0,1),
                    ('available','Available','available','original',0,1),
                    ('default','Default','default','original',0,1);
             INSERT INTO storage_jobs (id,recording_id,kind,created_at,status,priority)
             VALUES ('job-upgrade','upgrade','resolve',0,'queued',20),
                    ('job-available','available','resolve',0,'queued',10),
                    ('job-default','default','resolve',0,'queued',0);",
        )
        .execute(&database)
        .await
        .unwrap();
        database.close().await;
        let upgraded = open_database(&path).await.unwrap();
        let priorities: Vec<(String, i64)> =
            sqlx::query_as("SELECT id,priority FROM storage_jobs ORDER BY id")
                .fetch_all(&upgraded)
                .await
                .unwrap();
        assert_eq!(
            priorities,
            [
                ("job-available".into(), 20),
                ("job-default".into(), 20),
                ("job-upgrade".into(), 10),
            ]
        );
        sqlx::query("INSERT INTO storage_playback_presence VALUES ('device',0,'upgrade',1)")
            .execute(&upgraded)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn fixed_radio_migration_preserves_legacy_station_stream_and_queue() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy-radio.sqlite");
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(sqlite_options(&path))
            .await
            .unwrap();
        let previous = Migrator {
            migrations: Cow::Owned(
                MIGRATIONS
                    .iter()
                    .filter(|m| m.version < 108)
                    .cloned()
                    .collect(),
            ),
            ..Migrator::DEFAULT
        };
        previous.run(&db).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO users VALUES ('user','User','user','hash','user','active',1,0,0);
             INSERT INTO devices(id,user_id,name,platform,last_seen) VALUES ('device','user','Device','windows',0);
             INSERT INTO radio_stations (id,user_id,source,seed_kind,seed_id,config_version,created_at,updated_at)
               VALUES ('station','user','user','recording','song','legacy',1,2);
             INSERT INTO radio_station_items VALUES ('station',0,'song');
             INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
               VALUES ('song','Song','song','master',1,1),('other','Other','other','master',1,1);
             INSERT INTO playlists (id,user_id,title,revision) VALUES ('playlist','user','Saved songs',7);
             INSERT INTO playlist_items (id,user_id,playlist_id,recording_id,order_key)
               VALUES ('first','user','playlist','other',0),('second','user','playlist','song',1);
             INSERT INTO recommendation_streams
               (id,user_id,device_id,station_id,kind,config_version,revision,issued,last_activity_at,expires_at)
               VALUES ('stream','user','device','station','radio','legacy',2,'[\"song\"]',1,100);
             INSERT INTO recommendation_stream_batches(stream_id,revision,response,created_at)
               VALUES ('stream',2,'{\"legacy\":true}',1);",
        ).execute(&db).await.unwrap();
        db.close().await;
        let db = open_database(&path).await.unwrap();
        let row: (String,i64,String,Option<i64>,String,String) = sqlx::query_as(
            "SELECT r.source,s.revision,s.issued,s.radio_snapshot_revision,b.response,i.recording_id
             FROM recommendation_streams s JOIN radio_stations r ON r.id=s.station_id
             JOIN recommendation_stream_batches b ON b.stream_id=s.id
             JOIN radio_station_items i ON i.station_id=r.id",
        ).fetch_one(&db).await.unwrap();
        assert_eq!(
            row,
            (
                "user".into(),
                2,
                r#"["song"]"#.into(),
                None,
                r#"{"legacy":true}"#.into(),
                "song".into()
            )
        );
        let playlist: Vec<(String, String, i64, String)> = sqlx::query_as(
            "SELECT p.user_id,p.title,p.revision,i.recording_id
             FROM playlists p JOIN playlist_items i ON i.playlist_id=p.id
             WHERE p.id='playlist' ORDER BY i.order_key",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert_eq!(
            playlist,
            [
                ("user".into(), "Saved songs".into(), 7, "other".into()),
                ("user".into(), "Saved songs".into(), 7, "song".into()),
            ]
        );
        assert!(sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&db)
            .await
            .unwrap()
            .is_empty());
    }
}
