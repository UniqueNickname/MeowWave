//! Measure the production queue under one or two configured workers with the
//! same fixtures; rely on ordering and fenced rows for correctness assertions.
use super::*;
use crate::scheduler::{calendar, radio, snapshot_schedule};
use std::collections::BTreeMap;

async fn add_profiles(db: &SqlitePool, owner: &str, count: usize, now: i64) {
    for profile in 1..count {
        let id = format!("synthetic-profile-{profile}");
        super::super::fixtures::add_user(db, &id).await;
        sqlx::query(
            "INSERT INTO likes(user_id,entity_id,active,version,changed_at)
             SELECT ?1,entity_id,active,version,changed_at FROM likes WHERE user_id=?2",
        )
        .bind(&id)
        .bind(owner)
        .execute(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO taste_profiles(user_id,version,source_watermark,credit_revision,config_version,profile,updated_at,valid_until)
             SELECT ?1,version,source_watermark,credit_revision,config_version,profile,updated_at,valid_until
               FROM taste_profiles WHERE user_id=?2",
        )
        .bind(&id)
        .bind(owner)
        .execute(db)
        .await
        .unwrap();
        add_stations(db, &id, 4, now).await;
    }
    add_stations(db, owner, 4, now).await;
}

async fn add_stations(db: &SqlitePool, owner: &str, count: usize, now: i64) {
    for index in 1..=count {
        let seed = format!("00000000-0000-4000-8000-{index:012}");
        sqlx::query(
            "INSERT INTO radio_stations
             (id,user_id,seed_kind,seed_id,config_version,created_at,updated_at)
             VALUES (?1,?2,'recording',?3,'synthetic',?4,?4)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(owner)
        .bind(seed)
        .bind(now)
        .execute(db)
        .await
        .unwrap();
    }
}

async fn add_specialized_evidence(db: &SqlitePool, account: &ActiveAccount, now: i64) {
    // Synthetic local observations satisfy the normal ranking gates; this
    // fixed snapshot worker never contacts the provider or downloads audio.
    sqlx::query(
        "INSERT INTO recording_sources(id,recording_id,provider,external_key)
         SELECT id,id,'youtube',printf('S%010d',CAST(substr(id,25) AS INTEGER)) FROM recordings",
    )
    .execute(db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playback_attempts
            (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
             duration_ms,unique_ms,union_ranges,context,terminal)
         SELECT ?1,entity_id,?2,entity_id,1,?3,120000,180000,120000,'[]','{}','finish'
           FROM likes WHERE user_id=?2 AND active=1",
    )
    .bind(&account.device_id)
    .bind(&account.user_id)
    .bind(now - 60 * 86_400_000)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "run explicitly; synthetic scheduler and playback-metadata response pressure"]
async fn benchmark_recommendation_dispatch() {
    for workers in [1, 2] {
        let directory = tempfile::tempdir().unwrap();
        let (db, app, account, token) = setup(directory.path(), 12_500, 10_000).await;
        let now = clock().unwrap();
        add_specialized_evidence(&db, &account, now).await;
        call(&app, "/v1/me/taste/profile", Some(&token), None).await;
        add_profiles(&db, &account.user_id, 4, now).await;
        sqlx::query("UPDATE recommendation_dispatch SET max_concurrent=? WHERE id=1")
            .bind(workers)
            .execute(&db)
            .await
            .unwrap();

        // Normal admission timestamps stay comparable with manual work; the
        // scheduler evaluates every distinct kind against its real window.
        let mut writer = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        radio::admit(&mut writer, now).await.unwrap();
        for kind in [
            "daily_mix",
            "weekly_releases",
            "thematic",
            "acoustic",
            "discovery",
            "forgotten",
            "radio_recording",
            "radio_artist",
        ] {
            let scheduled = calendar::mechanism(&mut writer, kind, now).await.unwrap();
            sqlx::query(
                "INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,enqueued_at,manual_priority)
                 VALUES (lower(hex(randomblob(16))),?1,?2,?3,'queued',?4,?5,?5,1)",
            )
            .bind(kind)
            .bind(&account.user_id)
            .bind(&scheduled.slot.date)
            .bind(scheduled.slot.starts)
            .bind(now)
            .execute(&mut *writer)
            .await
            .unwrap();
        }
        let queued: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE status='queued'")
            .fetch_one(&mut *writer)
            .await
            .unwrap();
        writer.commit().await.unwrap();
        assert_eq!(
            queued, 14,
            "8 manual plus the global cap of 6 recording stations"
        );

        let start = Instant::now();
        let mut api = Vec::new();
        let snapshot_db = crate::scheduler::runtime::snapshot_pool(&db);
        // Each dispatch is bounded. Run enough waves to cover the input even
        // with one worker and report separately any delayed/retried entries.
        for _ in 0..8 {
            let (result, mut chunk) = tokio::join!(
                snapshot_schedule::dispatch(&snapshot_db, clock, false),
                api_samples(&app, &token, 25),
            );
            result.unwrap();
            api.append(&mut chunk);
        }
        let running: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE status='running'")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(running, 0, "dispatch must leave no live attempt of its own");
        let states: Vec<(String, i64)> =
            sqlx::query_as("SELECT status,count(*) FROM jobs GROUP BY status ORDER BY status")
                .fetch_all(&db)
                .await
                .unwrap();
        println!(
            "dispatch workers={workers} profiles=4 stations=16 seeded_jobs={queued} states={states:?} wall_ms={:.3} canonical_api_p95_ms={:.3}",
            ms(start), percentile(&mut api, 95)
        );
        let attempts: Vec<(String, String, Option<i64>)> = sqlx::query_as(
            "SELECT kind,outcome,CASE WHEN finish_ms>=start_ms THEN finish_ms-start_ms END
             FROM recommendation_job_history ORDER BY kind,seq",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        assert!(!attempts.is_empty());
        if workers == 1 {
            for required in ["discovery", "forgotten"] {
                assert!(
                    attempts
                        .iter()
                        .any(|(kind, outcome, _)| kind == required && outcome == "succeeded"),
                    "{required}: workload must include a real publication"
                );
            }
        }
        let mut grouped = BTreeMap::<(String, String), Vec<f64>>::new();
        for (kind, outcome, elapsed) in attempts {
            if let Some(elapsed) = elapsed {
                grouped
                    .entry((kind, outcome))
                    .or_default()
                    .push(elapsed as f64);
            }
        }
        for ((kind, outcome), mut wall) in grouped {
            println!(
                "attempt workers={workers} kind={kind} outcome={outcome} count={} wall_p95_ms={:.3}",
                wall.len(), percentile(&mut wall, 95)
            );
        }
    }
}
